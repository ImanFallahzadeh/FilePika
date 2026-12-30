//! A share owns one immutable snapshot. No network path is mapped to the filesystem.
mod connect;
mod nearby;
mod server;
#[cfg(test)]
mod tests;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use filepika_core::operations::{Control, archive};
pub use nearby::{Discovery, Peer};
use ring::rand::{SecureRandom, SystemRandom};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{self, Read, Write},
    net::{Ipv4Addr, SocketAddrV4, TcpListener},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Network {
    pub ip: Ipv4Addr,
    mask: Ipv4Addr,
}

impl Network {
    fn contains(self, ip: Ipv4Addr) -> bool {
        (u32::from(self.ip) ^ u32::from(ip)) & u32::from(self.mask) == 0
    }
}

pub fn networks() -> io::Result<Vec<Network>> {
    let mut networks = vec![];
    for interface in if_addrs::get_if_addrs()? {
        if let if_addrs::IfAddr::V4(v) = interface.addr
            && (v.ip.is_private() || v.ip.is_link_local())
            && !v.netmask.is_unspecified()
        {
            networks.push(Network {
                ip: v.ip,
                mask: v.netmask,
            });
        }
    }
    networks.sort_by_key(|n| (n.ip.is_link_local(), n.ip.octets()[0] != 192, n.ip));
    networks.dedup_by_key(|n| n.ip);
    Ok(networks)
}

pub fn qr(url: &str) -> io::Result<image::RgbaImage> {
    let code = qrcode::QrCode::new(url).map_err(io::Error::other)?;
    let side = (code.width() as u32 + 8) * 6;
    Ok(image::RgbaImage::from_fn(side, side, |x, y| {
        let a = x as usize / 6;
        let b = y as usize / 6;
        let range = 4..code.width() + 4;
        let black =
            range.contains(&a) && range.contains(&b) && code[(a - 4, b - 4)] == qrcode::Color::Dark;
        if black {
            image::Rgba([0, 0, 0, 255])
        } else {
            image::Rgba([255; 4])
        }
    }))
}

#[derive(Default)]
pub struct Job {
    control: Control,
    pub bytes: AtomicU64,
    pub total: AtomicU64,
}
impl Job {
    pub fn cancel(&self) {
        self.control.cancel();
    }
    fn check(&self) -> io::Result<()> {
        if self.control.cancelled() {
            Err(io::Error::other("Share stopped."))
        } else {
            Ok(())
        }
    }
    pub fn progress(&self) -> (u64, u64) {
        let total = self.total.load(Ordering::Relaxed);
        if total == 0 {
            let p = self.control.snapshot();
            (p.bytes, p.size)
        } else {
            (self.bytes.load(Ordering::Relaxed), total)
        }
    }
}

struct Payload {
    _temp: tempfile::TempDir,
    path: PathBuf,
    name: String,
    size: u64,
    hash: String,
}

fn snapshot(paths: &[PathBuf], job: &Job) -> io::Result<Payload> {
    job.check()?;
    let first = paths
        .first()
        .ok_or_else(|| io::Error::other("Select files or folders."))?;
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    let temp = builder.prefix("FilePika-Share-").tempdir()?;
    let meta = first.symlink_metadata()?;
    let single = paths.len() == 1 && meta.is_file();
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return Err(io::Error::other("Reparse points cannot be shared."));
        }
    }
    let (name, path, mut input) = if single {
        let name = first.file_name().unwrap().to_string_lossy().into_owned();
        (name, temp.path().join("payload"), File::open(first)?)
    } else {
        let name = "FilePika Share.zip";
        let path = archive::create(paths, temp.path(), name, "", &job.control)?;
        let input = File::open(&path)?;
        (name.to_owned(), path, input)
    };
    let size = input.metadata()?.len();
    job.total.store(size, Ordering::Relaxed);
    let mut output = if single {
        Some(File::create_new(&path)?)
    } else {
        None
    };
    let mut hash = Sha256::new();
    let mut buf = vec![0; 128 * 1024];
    let mut bytes = 0;
    loop {
        job.check()?;
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        bytes += n as u64;
        if bytes > size {
            return Err(io::Error::other("Source changed."));
        }
        hash.update(&buf[..n]);
        if let Some(out) = output.as_mut() {
            out.write_all(&buf[..n])?;
        }
        job.bytes.store(bytes, Ordering::Relaxed);
    }
    if bytes != size {
        return Err(io::Error::other("Source changed."));
    }
    Ok(Payload {
        _temp: temp,
        path,
        name,
        size,
        hash: B64.encode(hash.finalize()),
    })
}

struct State {
    file: Option<Payload>,
    inbox: Option<connect::Inbox>,
    job: Arc<Job>,
    deadline: Instant,
    token: String,
    pin: String,
    failures: AtomicUsize,
    active: AtomicUsize,
    completed: AtomicUsize,
}
impl State {
    fn live(&self) -> bool {
        !self.job.control.cancelled() && Instant::now() < self.deadline
    }
}

pub struct Session {
    #[cfg(test)]
    peer: Peer,
    state: Arc<State>,
    pub url: String,
    pub id: String,
    pub discoverable: bool,
    pub fingerprint: String,
}
impl Drop for Session {
    fn drop(&mut self) {
        self.state.job.cancel();
    }
}
impl Session {
    pub fn remaining(&self) -> u64 {
        self.state
            .deadline
            .saturating_duration_since(Instant::now())
            .as_secs()
    }
    pub fn pin(&self) -> &str {
        if self.state.failures.load(Ordering::Relaxed) >= 5 {
            "Locked"
        } else {
            &self.state.pin
        }
    }
    pub fn name(&self) -> &str {
        self.state
            .file
            .as_ref()
            .map_or("Connect inbox", |f| &f.name)
    }
    pub fn size(&self) -> u64 {
        self.state.file.as_ref().map_or(0, |f| f.size)
    }
    pub fn sent(&self) -> u64 {
        self.state.job.bytes.load(Ordering::Relaxed)
    }
    pub fn completed(&self) -> usize {
        self.state.completed.load(Ordering::Relaxed)
    }
}

pub fn start(paths: &[PathBuf], net: Network, job: Arc<Job>) -> io::Result<Session> {
    let file = snapshot(paths, &job)?;
    launch(Some(file), None, net, job)
}
pub fn inbox(folder: PathBuf, net: Network, job: Arc<Job>) -> io::Result<Session> {
    launch(None, Some(connect::Inbox::new(folder)?), net, job)
}
fn launch(
    file: Option<Payload>,
    inbox: Option<connect::Inbox>,
    net: Network,
    job: Arc<Job>,
) -> io::Result<Session> {
    let listener = TcpListener::bind((net.ip, 0))?;
    listener.set_nonblocking(true)?;
    let address = SocketAddrV4::new(net.ip, listener.local_addr()?.port());
    let mut random = [0; 28];
    SystemRandom::new()
        .fill(&mut random)
        .map_err(|_| io::Error::other("Random source unavailable."))?;
    let token = B64.encode(&random[..24]);
    let pin = format!(
        "{:08}",
        u32::from_le_bytes(random[24..].try_into().unwrap()) % 100_000_000
    );
    let key =
        rcgen::generate_simple_self_signed(vec![net.ip.to_string()]).map_err(io::Error::other)?;
    let cert = key.cert.der().clone();
    let tls = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(io::Error::other)?
    .with_no_client_auth()
    .with_single_cert(
        vec![cert.clone()],
        rustls::pki_types::PrivatePkcs8KeyDer::from(key.signing_key.serialize_der()).into(),
    )
    .map_err(io::Error::other)?;
    job.check()?;
    job.bytes.store(0, Ordering::Relaxed);
    let state = Arc::new(State {
        file,
        inbox,
        job,
        deadline: Instant::now() + Duration::from_secs(900),
        token,
        pin,
        failures: 0.into(),
        active: 0.into(),
        completed: 0.into(),
    });
    let peer = Peer {
        address,
        der: cert.to_vec(),
        inbox: state.inbox.is_some(),
    };
    let advert = if net.ip.is_loopback() {
        None
    } else {
        nearby::advertise(&peer).ok()
    };
    let session = Session {
        #[cfg(test)]
        peer: peer.clone(),
        url: format!("https://{address}/{}/", state.token),
        id: peer.id(),
        fingerprint: peer.fingerprint(),
        state: state.clone(),
        discoverable: advert.is_some(),
    };
    std::thread::Builder::new()
        .name("FilePika Share".into())
        .spawn(move || {
            let _advert = advert;
            server::listen(listener, net, state, Arc::new(tls));
        })?;
    Ok(session)
}
