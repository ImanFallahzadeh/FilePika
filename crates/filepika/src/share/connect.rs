//! A single, reviewable upload per inbox. Sender never chooses a local path.
use super::*;

use std::sync::Mutex;
use tempfile::NamedTempFile;

pub(super) const CHUNK: usize = 2 * 1024 * 1024;
const MAX: u64 = 16 * 1024 * 1024 * 1024;
const TEXT_MAX: u64 = 64 * 1024;
const BAD: &str = "400 Bad Request";
const BUSY: &str = "409 Conflict";
const OK: &str = "200 OK";

pub(super) struct Inbox {
    folder: PathBuf,
    current: Mutex<Option<Incoming>>,
}
struct Incoming {
    info: Offer,
    temp: Option<NamedTempFile>,
    clipboard: Vec<u8>,
    hash: Sha256,
    digest: String,
}
#[derive(Clone)]
pub struct Offer {
    pub id: String,
    pub name: String,
    pub size: u64,
    pub received: u64,
    pub text: bool,
    pub preview: String,
}
impl Inbox {
    pub(super) fn new(folder: PathBuf) -> io::Result<Self> {
        if !folder.is_dir() {
            return Err(io::Error::other("Open a local destination folder."));
        }
        Ok(Self {
            folder,
            current: Mutex::default(),
        })
    }
    pub(super) fn append<'a>(&self, field: impl Fn(&str) -> &'a str, body: &[u8]) -> &'static str {
        let id = field("x-id");
        let digest = field("x-sha256");
        let text = field("x-kind") == "text";
        let (Ok(size), Ok(offset), Ok(raw)) = (
            field("x-size").parse::<u64>(),
            field("x-offset").parse::<u64>(),
            B64.decode(field("x-name")),
        ) else {
            return BAD;
        };
        let Ok(name) = String::from_utf8(raw) else {
            return BAD;
        };
        if !matches!(B64.decode(id),Ok(bytes) if bytes.len()==16)
            || (!digest.is_empty() && !matches!(B64.decode(digest),Ok(bytes) if bytes.len()==32))
            || size > if text { TEXT_MAX } else { MAX }
            || offset > size
            || body.len() as u64 > size - offset
            || (body.is_empty() && size != 0)
            || name.len() > 255
            || name.starts_with('.')
            || name.contains(':')
            || name
                .chars()
                .any(|c| c.is_control() || ('\u{202a}'..='\u{202e}').contains(&c))
            || filepika_core::operations::child(&self.folder, &name).is_err()
        {
            return BAD;
        }
        let mut slot = self.current.lock().unwrap();
        if slot.is_none() {
            if offset != 0 {
                return BUSY;
            }
            let temp = if text {
                None
            } else {
                let Ok(temp) = tempfile::Builder::new()
                    .prefix(".filepika-")
                    .tempfile_in(&self.folder)
                else {
                    return "507 Insufficient Storage";
                };
                Some(temp)
            };
            *slot = Some(Incoming {
                clipboard: Vec::new(),
                info: Offer {
                    id: id.into(),
                    name: name.clone(),
                    size,
                    received: 0,
                    text,
                    preview: String::new(),
                },
                temp,
                hash: Sha256::new(),
                digest: digest.into(),
            });
        }
        let item = slot.as_mut().unwrap();
        let o = &mut item.info;
        if o.id != id || o.name != name || o.size != size || o.text != text || item.digest != digest
        {
            return BUSY;
        }
        // Replayed chunks after a lost response must not be appended twice.
        if offset < o.received && offset + body.len() as u64 <= o.received {
            return OK;
        }
        if offset != o.received {
            return BUSY;
        }
        if text {
            item.clipboard.extend_from_slice(body);
        } else if item.temp.as_mut().unwrap().write_all(body).is_err() {
            *slot = None;
            return "507 Insufficient Storage";
        }
        item.hash.update(body);
        o.received += body.len() as u64;
        if o.received == size
            && !digest.is_empty()
            && B64.encode(item.hash.clone().finalize()) != digest
        {
            *slot = None;
            return "422 Unprocessable Content";
        }
        if text && o.received == size {
            let Ok(value) = std::str::from_utf8(&item.clipboard) else {
                *slot = None;
                return BAD;
            };
            o.preview = value
                .chars()
                .take(120)
                .flat_map(char::escape_debug)
                .collect();
        }
        OK
    }
}
impl Session {
    pub fn is_inbox(&self) -> bool {
        self.state.inbox.is_some()
    }
    pub fn offer(&self) -> Option<Offer> {
        Some(
            self.state
                .inbox
                .as_ref()?
                .current
                .lock()
                .unwrap()
                .as_ref()?
                .info
                .clone(),
        )
    }
    pub fn review(&self, id: &str, accept: bool) -> io::Result<Option<String>> {
        let invalid = || io::Error::other("This transfer is no longer available.");
        let inbox = self.state.inbox.as_ref().ok_or_else(invalid)?;
        let mut slot = inbox.current.lock().unwrap();
        let item = slot
            .as_mut()
            .filter(|i| i.info.id == id)
            .ok_or_else(invalid)?;
        if !accept {
            *slot = None;
            return Ok(None);
        }
        if !self.state.live() || item.info.received != item.info.size {
            return Err(invalid());
        }
        if item.info.text {
            let text =
                String::from_utf8(std::mem::take(&mut item.clipboard)).map_err(io::Error::other)?;
            *slot = None;
            return Ok(Some(text));
        }
        let path = filepika_core::operations::child(&inbox.folder, &item.info.name)?;
        let mut item = slot.take().unwrap();
        if let Err(e) = item.temp.take().unwrap().persist_noclobber(path) {
            item.temp = Some(e.file);
            *slot = Some(item);
            return Err(e.error);
        }
        Ok(None)
    }
}
impl Peer {
    pub fn push(
        &self,
        pin: &str,
        paths: &[PathBuf],
        text: Option<String>,
        job: &Job,
    ) -> io::Result<()> {
        if !self.inbox || pin.len() != 8 || !pin.bytes().all(|b| b.is_ascii_digit()) {
            return Err(io::Error::other("Enter the inbox code."));
        }
        job.check()?;
        let agent = self.agent();
        let url = format!("https://{}", self.address);
        let explain = |e| match e {
            ureq::Error::StatusCode(403) => io::Error::other("Incorrect inbox code."),
            ureq::Error::StatusCode(429) => io::Error::other("Code locked. Restart the inbox."),
            ureq::Error::StatusCode(409) => io::Error::other(
                "Inbox busy. Ask the receiver to save or discard the previous transfer.",
            ),
            _ => io::Error::other(e),
        };
        let response = agent
            .post(format!("{url}/pair"))
            .header("X-FilePika-Code", pin)
            .send_empty()
            .map_err(explain)?;
        if response.status() != 204 {
            return Err(io::Error::other("Not a Connect inbox."));
        }
        let snapshot;
        let (name, size, hash, kind, mut input): (_, _, _, _, Box<dyn Read>) =
            if let Some(text) = text {
                if text.is_empty() || text.len() as u64 > TEXT_MAX {
                    return Err(io::Error::other("Choose up to 64 KiB of clipboard text."));
                }
                (
                    "Clipboard.txt".to_owned(),
                    text.len() as u64,
                    B64.encode(Sha256::digest(text.as_bytes())),
                    "text",
                    Box::new(io::Cursor::new(text.into_bytes())),
                )
            } else {
                snapshot = super::snapshot(paths, job)?;
                (
                    snapshot.name,
                    snapshot.size,
                    snapshot.hash,
                    "file",
                    Box::new(File::open(snapshot.path)?),
                )
            };
        if size > MAX {
            return Err(io::Error::other("Transfers are limited to 16 GiB."));
        }
        let mut random = [0; 16];
        SystemRandom::new()
            .fill(&mut random)
            .map_err(|_| io::Error::other("Random source unavailable."))?;
        let id = B64.encode(random);
        let mut buf = vec![0; CHUNK];
        let mut offset = 0;
        job.total.store(size, Ordering::Relaxed);
        job.bytes.store(0, Ordering::Relaxed);
        loop {
            let len = (size - offset).min(CHUNK as u64) as usize;
            input.read_exact(&mut buf[..len])?;
            for attempt in 0..4 {
                job.check()?;
                let result = agent
                    .post(format!("{url}/upload"))
                    .header("X-FilePika-Code", pin)
                    .header("X-Name", B64.encode(&name))
                    .header("X-Size", size.to_string())
                    .header("X-Id", &id)
                    .header("X-Kind", kind)
                    .header("X-Sha256", &hash)
                    .header("X-Offset", offset.to_string())
                    .send(&buf[..len]);
                match result {
                    Ok(r) if r.status() == 200 => break,
                    Ok(_) => return Err(io::Error::other("Unexpected inbox response.")),
                    Err(
                        ureq::Error::Io(_)
                        | ureq::Error::Timeout(_)
                        | ureq::Error::ConnectionFailed,
                    ) if attempt < 3 => {
                        std::thread::sleep(Duration::from_millis(400 * (attempt + 1)))
                    }
                    Err(e) => return Err(explain(e)),
                }
            }
            offset += len as u64;
            job.bytes.store(offset, Ordering::Relaxed);
            if offset == size {
                return Ok(());
            }
        }
    }
}
