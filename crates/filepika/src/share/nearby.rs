use super::*;
use mdns_sd::{IfKind, ServiceDaemon, ServiceEvent, ServiceInfo};
use std::collections::HashMap;
use ureq::tls::{Certificate, RootCerts, TlsConfig};

const KIND: &str = "_filepika._tcp.local.";
#[derive(Clone, PartialEq, Eq)]
pub struct Peer {
    pub inbox: bool,
    pub address: SocketAddrV4,
    pub(super) der: Vec<u8>,
}

pub(super) struct Daemon(ServiceDaemon, Option<String>);
impl Drop for Daemon {
    fn drop(&mut self) {
        if let Some(name) = &self.1 {
            let _ = self.0.unregister(name);
        }
        let _ = self.0.shutdown();
    }
}
fn daemon(ip: Ipv4Addr) -> mdns_sd::Result<Daemon> {
    let d = Daemon(ServiceDaemon::new()?, None);
    d.0.disable_interface(IfKind::All)?;
    d.0.enable_interface(IfKind::Addr(ip.into()))?;
    Ok(d)
}

fn service(peer: &Peer) -> mdns_sd::Result<ServiceInfo> {
    // Only public certificate bytes go into DNS. Never advertise names, links or PINs.
    let mut props = HashMap::new();
    for (i, part) in B64.encode(&peer.der).as_bytes().chunks(190).enumerate() {
        props.insert(
            format!("cert{i}"),
            String::from_utf8_lossy(part).into_owned(),
        );
    }
    if peer.inbox {
        props.insert("mode".into(), "inbox".into());
    }
    let name = format!("filepika-{}", peer.id());
    ServiceInfo::new(
        KIND,
        &name,
        &format!("{name}.local."),
        peer.address.ip().to_string(),
        peer.address.port(),
        props,
    )
}
pub(super) fn advertise(peer: &Peer) -> mdns_sd::Result<Daemon> {
    let mut d = daemon(*peer.address.ip())?;
    let info = service(peer)?;
    d.1 = Some(info.get_fullname().to_owned());
    d.0.register(info)?;
    Ok(d)
}

pub struct Discovery {
    _daemon: Daemon,
    events: mdns_sd::Receiver<ServiceEvent>,
    net: Network,
    pub peers: Vec<Peer>,
}
impl Discovery {
    pub fn start(net: Network) -> mdns_sd::Result<Self> {
        let d = daemon(net.ip)?;
        let events = d.0.browse(KIND)?;
        Ok(Self {
            _daemon: d,
            events,
            net,
            peers: vec![],
        })
    }
    pub fn poll(&mut self) {
        for event in self.events.try_iter().take(64) {
            match event {
                ServiceEvent::ServiceResolved(info) => {
                    let Some(ip) = info
                        .get_addresses_v4()
                        .into_iter()
                        .find(|ip| self.net.contains(*ip) && !ip.is_broadcast())
                    else {
                        continue;
                    };
                    let cert = (0..6)
                        .map_while(|i| info.get_property_val_str(&format!("cert{i}")))
                        .collect::<String>();
                    let Ok(der) = B64.decode(cert) else { continue };
                    if der.is_empty() || info.get_port() < 1024 {
                        continue;
                    }
                    let peer = Peer {
                        address: SocketAddrV4::new(ip, info.get_port()),
                        der,
                        inbox: info.get_property_val_str("mode") == Some("inbox"),
                    };
                    if info.get_fullname() != format!("filepika-{}.{KIND}", peer.id()) {
                        continue;
                    }
                    if self.peers.len() < 32 && !self.peers.contains(&peer) {
                        self.peers.push(peer);
                    }
                }
                ServiceEvent::ServiceRemoved(_, name) => self
                    .peers
                    .retain(|p| name != format!("filepika-{}.{KIND}", p.id())),
                _ => {}
            }
        }
    }
}

impl Peer {
    pub fn fingerprint(&self) -> String {
        Sha256::digest(&self.der)
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect()
    }
    pub fn id(&self) -> String {
        self.fingerprint()[..12].to_ascii_lowercase()
    }

    pub(super) fn agent(&self) -> ureq::Agent {
        let cert = Certificate::from_der(&self.der).to_owned();
        let tls = TlsConfig::builder()
            .root_certs(RootCerts::new_with_certs(&[cert]))
            .build();
        ureq::Agent::new_with_config(
            ureq::Agent::config_builder()
                .https_only(true)
                .tls_config(tls)
                .proxy(None)
                .max_redirects(0)
                .timeout_send_body(Some(Duration::from_secs(30)))
                .timeout_connect(Some(Duration::from_secs(6)))
                .timeout_recv_response(Some(Duration::from_secs(12)))
                .timeout_per_read(Some(Duration::from_secs(30)))
                .build(),
        )
    }

    pub fn receive(&self, pin: &str, folder: &Path, job: &Job) -> io::Result<PathBuf> {
        if pin.len() != 8 || !pin.bytes().all(|b| b.is_ascii_digit()) {
            return Err(io::Error::other("Enter the 8-digit code."));
        }
        let agent = self.agent();
        let mut partial = tempfile::NamedTempFile::new_in(folder)?;
        let mut hash = Sha256::new();
        let mut offset = 0;
        let mut expected = None;
        let mut buffer = vec![0; 128 * 1024];
        for attempt in 0..4 {
            job.check()?;
            if attempt > 0 {
                std::thread::sleep(Duration::from_millis(400 * attempt));
            }
            let mut req = agent
                .get(format!("https://{}/receive", self.address))
                .header("X-FilePika-Code", pin)
                .header("Accept-Encoding", "identity");
            if offset != 0 {
                req = req.header("Range", format!("bytes={offset}-"));
            }
            let response = match req.call() {
                Ok(r) => r,
                Err(
                    ureq::Error::Io(_) | ureq::Error::Timeout(_) | ureq::Error::ConnectionFailed,
                ) if attempt < 3 => continue,
                Err(ureq::Error::StatusCode(403)) => {
                    return Err(io::Error::other("Incorrect share code."));
                }
                Err(ureq::Error::StatusCode(429)) => {
                    return Err(io::Error::other(
                        "Pairing locked. Ask the sender to restart sharing.",
                    ));
                }
                Err(e) => return Err(io::Error::other(e)),
            };
            let invalid = || io::Error::other("Invalid FilePika transfer.");
            let header = |k: &str| {
                response
                    .headers()
                    .get(k)
                    .and_then(|v| v.to_str().ok())
                    .ok_or_else(invalid)
            };
            let length: u64 = header("content-length")?.parse().map_err(|_| invalid())?;
            let size = length.checked_add(offset).ok_or_else(invalid)?;
            if size > 16 * 1024 * 1024 * 1024
                || (offset == 0 && response.status() != 200)
                || (offset != 0
                    && (response.status() != 206
                        || header("content-range")?
                            != format!("bytes {offset}-{}/{size}", size - 1)))
            {
                return Err(invalid());
            }
            let name = String::from_utf8(
                B64.decode(header("x-filepika-name")?)
                    .map_err(|_| invalid())?,
            )
            .map_err(|_| invalid())?;
            if name.starts_with('.') || name.chars().any(char::is_control) || name.contains(':') {
                return Err(invalid());
            }
            let path = filepika_core::operations::child(folder, &name)?;
            if path.try_exists()? {
                return Err(io::Error::other(
                    "File already exists. Choose another folder.",
                ));
            }
            let digest = header("x-filepika-sha256")?.to_owned();
            let info = (path.clone(), digest.clone(), size);
            if expected.as_ref().is_some_and(|last| last != &info) {
                return Err(invalid());
            }
            expected = Some(info);
            job.total.store(size, Ordering::Relaxed);
            let mut reader = response.into_body().into_reader();
            while offset < size {
                job.check()?;
                let n = match reader.read(&mut buffer) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };
                if offset + n as u64 > size {
                    return Err(invalid());
                }
                partial.write_all(&buffer[..n])?;
                hash.update(&buffer[..n]);
                offset += n as u64;
                job.bytes.store(offset, Ordering::Relaxed);
            }
            if offset == size {
                if B64.encode(hash.finalize()) != digest {
                    return Err(io::Error::other("SHA-256 check failed."));
                }
                job.check()?;
                partial.persist_noclobber(&path).map_err(|e| e.error)?;
                return Ok(path);
            }
        }
        Err(io::Error::other("Transfer interrupted. Try again."))
    }
}
