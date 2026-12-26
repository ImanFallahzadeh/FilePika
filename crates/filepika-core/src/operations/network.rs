use super::{Control, child, invalid, metadata};
use serde::Deserialize;
use std::{
    collections::HashSet,
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Protocol {
    Sftp,
    Ftps,
    Ftp,
    Smb,
}
impl Protocol {
    pub fn label(self) -> &'static str {
        match self {
            Self::Sftp => "SFTP",
            Self::Ftps => "FTPS",
            Self::Ftp => "FTP",
            Self::Smb => "SMB",
        }
    }
    pub fn port(self) -> u16 {
        match self {
            Self::Sftp => 22,
            Self::Ftps | Self::Ftp => 21,
            Self::Smb => 445,
        }
    }
}
#[derive(Clone, Deserialize, Debug)]
#[serde(rename_all = "PascalCase")]
pub struct Item {
    pub name: String,
    pub size: i64,
    pub is_dir: bool,
}

mod cloud;
pub use cloud::{Account, Provider, accounts};

pub struct Remote(Connection);
enum Connection {
    Server(Server),
    Cloud(Account),
}
struct Server {
    exe: PathBuf,
    protocol: Protocol,
    host: String,
    port: u16,
    user: String,
    password: Zeroizing<String>,
    known_hosts: Option<PathBuf>,
}

fn base(exe: &Path) -> Command {
    let mut cmd = common(exe);
    cmd.args(["--config", if cfg!(windows) { "NUL" } else { "/dev/null" }]);
    cmd
}

fn common(exe: &Path) -> Command {
    let mut cmd = Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    // Ignore external rclone configs, backend overrides and log destinations.
    for (key, _) in std::env::vars_os() {
        if key
            .to_string_lossy()
            .to_ascii_uppercase()
            .starts_with("RCLONE_")
        {
            cmd.env_remove(key);
        }
    }
    cmd.args([
        "--ask-password=false",
        "--retries",
        "1",
        "--low-level-retries",
        "1",
        "--contimeout",
        "10s",
        "--timeout",
        "30s",
        "--log-level",
        "ERROR",
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::null());
    cmd
}

fn component(name: &str) -> io::Result<()> {
    if name.contains(':') || name.chars().any(char::is_control) {
        return Err(invalid("Unsupported file name"));
    }
    child(Path::new(""), name).map(|_| ())
}
pub fn directory(path: &str) -> io::Result<String> {
    for part in path.split('/').filter(|s| !s.is_empty()) {
        component(part)?;
    }
    Ok(if path == "/" {
        "/".into()
    } else {
        path.trim_end_matches('/').to_owned()
    })
}
pub fn join(dir: &str, name: &str) -> io::Result<String> {
    component(name)?;
    let dir = directory(dir)?;
    Ok(if dir.is_empty() {
        name.to_owned()
    } else {
        format!("{}/{name}", dir.trim_end_matches('/'))
    })
}
impl Remote {
    pub fn connect(
        exe: PathBuf,
        protocol: Protocol,
        host: &str,
        port: &str,
        user: &str,
        password: &str,
        known_hosts: Option<PathBuf>,
    ) -> io::Result<Self> {
        let host = host.trim();
        if !exe.is_absolute() || !exe.is_file() {
            return Err(invalid("Install rclone to use server connections"));
        }
        if host.is_empty()
            || !(host.parse::<std::net::Ipv6Addr>().is_ok()
                || host
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_')))
        {
            return Err(invalid("Enter a host name or IP without a scheme or port"));
        }
        let port = port
            .parse::<u16>()
            .ok()
            .filter(|n| *n != 0)
            .ok_or_else(|| invalid("Invalid port"))?;
        if user.is_empty()
            || user.chars().any(char::is_control)
            || password.contains(['\r', '\n', '\0'])
        {
            return Err(invalid("Enter a username and a single-line password"));
        }
        if protocol == Protocol::Sftp
            && !known_hosts
                .as_ref()
                .is_some_and(|p| p.is_absolute() && p.is_file())
        {
            return Err(invalid(
                "SFTP requires a verified host in ~/.ssh/known_hosts",
            ));
        }
        let password = if password.is_empty() {
            if protocol != Protocol::Sftp {
                return Err(invalid("Password required"));
            }
            Zeroizing::new(String::new())
        } else {
            let mut cmd = base(&exe);
            let mut proc = cmd.args(["obscure", "-"]).stdin(Stdio::piped()).spawn()?;
            let result = writeln!(proc.stdin.take().unwrap(), "{password}");
            let output = proc.wait_with_output()?;
            result?;
            if !output.status.success() {
                return Err(invalid("rclone could not prepare authentication"));
            }
            Zeroizing::new(String::from_utf8_lossy(&output.stdout).trim().to_owned())
        };
        Ok(Self(Connection::Server(Server {
            exe,
            protocol,
            host: host.into(),
            port,
            user: user.into(),
            password,
            known_hosts,
        })))
    }
}
impl Server {
    fn command(&self) -> Command {
        let mut cmd = base(&self.exe);
        let prefix = "RCLONE_CONFIG_FILEPIKA_";
        let backend = match self.protocol {
            Protocol::Sftp => "sftp",
            Protocol::Ftp | Protocol::Ftps => "ftp",
            Protocol::Smb => "smb",
        };
        let (domain, user) = if self.protocol == Protocol::Smb {
            self.user.split_once('\\').unwrap_or(("", &self.user))
        } else {
            ("", self.user.as_str())
        };
        for (key, val) in [
            ("TYPE", backend),
            ("HOST", &self.host),
            ("USER", user),
            ("PASS", self.password.as_str()),
        ] {
            cmd.env(format!("{prefix}{key}"), val);
        }
        cmd.env(format!("{prefix}PORT"), self.port.to_string());
        match self.protocol {
            Protocol::Sftp => {
                cmd.env(
                    format!("{prefix}KNOWN_HOSTS_FILE"),
                    self.known_hosts.as_ref().unwrap(),
                )
                .env(format!("{prefix}SKIP_LINKS"), "true")
                .env(format!("{prefix}SHELL_TYPE"), "none")
                .env(format!("{prefix}DISABLE_HASHCHECK"), "true");
                if self.password.is_empty() {
                    cmd.env(format!("{prefix}KEY_USE_AGENT"), "true");
                }
            }
            Protocol::Ftps => {
                cmd.env(format!("{prefix}EXPLICIT_TLS"), "true");
            }
            Protocol::Smb if !domain.is_empty() => {
                cmd.env(format!("{prefix}DOMAIN"), domain);
            }
            _ => (),
        }
        cmd
    }
}

fn execute(mut cmd: Command, c: &Control, listing: bool, failure: &str) -> io::Result<Vec<u8>> {
    c.check()?;
    let mut proc = cmd.spawn()?;
    let stdout = proc.stdout.take().unwrap();
    const LIMIT: u64 = 16 * 1024 * 1024;
    let reader = thread::spawn(move || {
        let mut bytes = Vec::new();
        stdout.take(LIMIT + 1).read_to_end(&mut bytes)?;
        Ok::<_, io::Error>(bytes)
    });
    let start = Instant::now();
    let status = loop {
        if c.cancelled() || (listing && start.elapsed() > Duration::from_secs(45)) {
            let _ = proc.kill();
            let _ = proc.wait();
            let _ = reader.join();
            c.check()?;
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "Network request timed out",
            ));
        }
        if let Some(status) = proc.try_wait()? {
            break status;
        }
        thread::sleep(Duration::from_millis(60));
    };
    let output = reader
        .join()
        .map_err(|_| io::Error::other("Network reader failed"))??;
    if output.len() > LIMIT as usize {
        return Err(invalid("Directory listing too large"));
    }
    if !status.success() {
        return Err(io::Error::other(failure.to_owned()));
    }
    Ok(output)
}

impl Remote {
    pub fn cloud(account: Account) -> Self {
        Self(Connection::Cloud(account))
    }

    fn command(&self) -> Command {
        match &self.0 {
            Connection::Server(server) => server.command(),
            Connection::Cloud(account) => account.command(),
        }
    }

    fn target(&self, path: &str) -> io::Result<String> {
        let name = match &self.0 {
            Connection::Server(_) => "filepika",
            Connection::Cloud(account) => account.name(),
        };
        Ok(format!("{name}:{}", directory(path)?))
    }

    fn run(&self, cmd: Command, c: &Control, listing: bool) -> io::Result<Vec<u8>> {
        let failure = match &self.0 {
            Connection::Server(server) => {
                let hint = match server.protocol {
                    Protocol::Sftp => "Check server, login, path and trusted SSH host key.",
                    Protocol::Ftps => {
                        "Check login, path, TLS certificate and explicit FTPS support."
                    }
                    _ => "Check server, login, path and permissions.",
                };
                format!("{} failed. {hint}", server.protocol.label())
            }
            Connection::Cloud(account) => format!(
                "{} failed. Check rclone authorization, folder or bucket and permissions.",
                account.provider().label()
            ),
        };
        execute(cmd, c, listing, &failure)
    }

    pub fn bucket_root(&self, path: &str) -> bool {
        matches!(&self.0,Connection::Cloud(account) if account.provider()==Provider::S3 && path.trim_matches('/').is_empty())
    }

    pub fn list(&self, path: &str, c: &Control) -> io::Result<Vec<Item>> {
        let mut cmd = self.command();
        cmd.arg("lsjson")
            .arg("--no-modtime")
            .arg("--no-mimetype")
            .arg(self.target(path)?);
        let data = self.run(cmd, c, true)?;
        let mut items: Vec<Item> =
            serde_json::from_slice(&data).map_err(|_| invalid("Invalid directory listing"))?;
        for item in &items {
            component(&item.name)?;
        }
        items.sort_by_cached_key(|e| (!e.is_dir, e.name.to_lowercase()));
        Ok(items)
    }
    fn copy_command(&self, folder: bool) -> Command {
        let mut cmd = self.command();
        if folder {
            cmd.args(["copy", "--create-empty-src-dirs"]);
        } else {
            cmd.arg("copyto");
        }
        cmd.arg("--immutable");
        cmd
    }

    pub fn download(
        &self,
        path: &str,
        items: &[Item],
        local: &Path,
        c: &Control,
    ) -> io::Result<()> {
        c.check()?;
        if items.is_empty() {
            return Err(invalid("Select remote files or folders"));
        }
        let mut names = HashSet::new();
        for item in items {
            c.check()?;
            reserve(&mut names, &item.name)?;
            match fs::symlink_metadata(child(local, &item.name)?) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                Err(e) => return Err(e),
                Ok(_) => {
                    return Err(invalid(&format!(
                        "Local name already exists: {}",
                        item.name
                    )));
                }
            }
        }
        // Keep every root private until all copies succeed, including empty directories.
        let stage = tempfile::tempdir_in(local)?;
        for (i, item) in items.iter().enumerate() {
            c.check()?;
            report(c, i, &item.name);
            let source = join(path, &item.name)?;
            let output = stage.path().join(&item.name);
            if item.is_dir {
                fs::create_dir(&output)?;
            }
            let mut cmd = self.copy_command(item.is_dir);
            cmd.arg(self.target(&source)?).arg(&output);
            self.run(cmd, c, false)?;
            let meta = metadata(&output)?;
            if meta.is_dir() != item.is_dir
                || (!item.is_dir && item.size >= 0 && meta.len() != item.size as u64)
            {
                return Err(invalid("Download type or size changed"));
            }
        }
        c.check()?;
        for (i, item) in items.iter().enumerate() {
            renamore::rename_exclusive(stage.path().join(&item.name), local.join(&item.name))
                .map_err(|e| {
                    io::Error::new(e.kind(), format!("Saved {i} items before failure: {e}"))
                })?;
        }
        Ok(())
    }

    pub fn upload(&self, path: &str, sources: &[PathBuf], c: &Control) -> io::Result<Vec<Item>> {
        c.check()?;
        if self.bucket_root(path) {
            return Err(invalid("Open an S3 bucket before uploading"));
        }
        if sources.is_empty() {
            return Err(invalid("Select local files or folders"));
        }
        let mut names: HashSet<_> = self
            .list(path, c)?
            .into_iter()
            .map(|e| e.name.to_lowercase())
            .collect();
        let mut items = Vec::new();
        for source in sources {
            c.check()?;
            if !source.is_absolute() {
                return Err(invalid("Expected an absolute source path"));
            }
            let name = local_name(source)?;
            reserve(&mut names, name)?;
            let meta = metadata(source)?;
            if meta.is_dir() {
                check_tree(source, c)?;
            }
            items.push(Item {
                name: name.to_owned(),
                is_dir: meta.is_dir(),
                size: if meta.is_dir() { -1 } else { meta.len() as i64 },
            });
        }
        for (i, (source, item)) in sources.iter().zip(&items).enumerate() {
            c.check()?;
            report(c, i, &item.name);
            let dest = join(path, &item.name)?;
            // A copy of an empty root has no children to create its destination.
            if item.is_dir {
                let mut mkdir = self.command();
                mkdir.arg("mkdir").arg(self.target(&dest)?);
                self.run(mkdir, c, false)?;
            }
            let mut cmd = self.copy_command(item.is_dir);
            cmd.arg(source).arg(self.target(&dest)?);
            self.run(cmd, c, false).map_err(|e| {
                io::Error::new(e.kind(), format!("{i} completed. {}: {e}", item.name))
            })?;
        }
        Ok(items)
    }
}

fn reserve(names: &mut HashSet<String>, name: &str) -> io::Result<()> {
    component(name)?;
    if !names.insert(name.to_lowercase()) {
        return Err(invalid(&format!("Name conflict: {name}")));
    }
    Ok(())
}
fn local_name(path: &Path) -> io::Result<&str> {
    path.file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| invalid("Invalid local name"))
}
fn check_tree(root: &Path, c: &Control) -> io::Result<()> {
    let mut pending = vec![root.to_owned()];
    while let Some(path) = pending.pop() {
        c.check()?;
        let mut names = HashSet::new();
        for child in fs::read_dir(path)? {
            c.check()?;
            let child = child?.path();
            reserve(&mut names, local_name(&child)?)?;
            if metadata(&child)?.is_dir() {
                pending.push(child)
            }
        }
    }
    Ok(())
}
fn report(c: &Control, index: usize, name: &str) {
    let mut progress = c.progress.lock().unwrap();
    progress.item = index + 1;
    progress.name = name.to_owned();
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paths_are_confined() {
        assert_eq!(join("/", "notes").unwrap(), "/notes");
        assert_eq!(join("", "notes").unwrap(), "notes");
        assert_eq!(join("share/sub/", "notes").unwrap(), "share/sub/notes");
        for bad in ["..", ".", "a/b", "a\\b", "C:bad", "bad\nname"] {
            assert!(join("share", bad).is_err())
        }
        assert!(directory("/home/../other").is_err());
    }
    #[test]
    fn requires_verified_hosts() {
        assert!(
            Remote::connect(
                std::env::current_exe().unwrap(),
                Protocol::Sftp,
                "localhost",
                "22",
                "user",
                "",
                None
            )
            .is_err()
        );
    }
    #[test]
    fn backend_configuration() {
        for protocol in [Protocol::Ftps, Protocol::Smb] {
            let remote = Remote(Connection::Server(Server {
                protocol,
                exe: std::env::current_exe().unwrap(),
                host: "example.invalid".into(),
                user: if protocol == Protocol::Smb {
                    r"DOMAIN\user"
                } else {
                    "user"
                }
                .into(),
                password: Zeroizing::new("secret-placeholder".into()),
                known_hosts: None,
                port: protocol.port(),
            }));
            let cmd = remote.command();
            let env = cmd
                .get_envs()
                .filter_map(|(k, v)| Some((k.to_str()?, v?.to_str()?)))
                .collect::<std::collections::HashMap<_, _>>();
            assert_eq!(env["RCLONE_CONFIG_FILEPIKA_USER"], "user");
            if protocol == Protocol::Smb {
                assert_eq!(env["RCLONE_CONFIG_FILEPIKA_DOMAIN"], "DOMAIN");
                assert_eq!(env["RCLONE_CONFIG_FILEPIKA_PORT"], "445");
            } else {
                assert_eq!(env["RCLONE_CONFIG_FILEPIKA_EXPLICIT_TLS"], "true");
            }
            assert!(!cmd.get_args().any(|arg| arg == "secret-placeholder"));
        }
    }
    #[test]
    #[ignore = "Run python scripts/test_network.py to provide the loopback servers"]
    fn loopback_transfer() {
        let exe = PathBuf::from(std::env::var_os("FILEPIKA_TEST_EXE").unwrap());
        let known = PathBuf::from(std::env::var_os("FILEPIKA_TEST_HOSTS").unwrap());
        for (protocol, key) in [(Protocol::Ftp, "FTP"), (Protocol::Sftp, "SFTP")] {
            let port = std::env::var(format!("FILEPIKA_TEST_{key}")).unwrap();
            let server = Remote::connect(
                exe.clone(),
                protocol,
                "127.0.0.1",
                &port,
                "tester",
                "local-only",
                Some(known.clone()),
            )
            .unwrap();
            let c = Control::default();
            if protocol == Protocol::Sftp {
                let untrusted = tempfile::NamedTempFile::new().unwrap();
                let unknown = Remote::connect(
                    exe.clone(),
                    protocol,
                    "127.0.0.1",
                    &port,
                    "tester",
                    "local-only",
                    Some(untrusted.path().to_owned()),
                )
                .unwrap();
                assert!(unknown.list("", &c).is_err());
            }
            let root = server.list("", &c).unwrap();
            assert!(root.iter().any(|e| e.is_dir && e.name == "docs"));
            let tmp = tempfile::tempdir().unwrap();
            let path = tmp.path().join(format!("{key} hello.txt"));
            std::fs::write(&path, "hello").unwrap();
            let tree = tmp.path().join(format!("{key} folder"));
            let empty = tmp.path().join(format!("{key} empty"));
            fs::create_dir_all(tree.join("nested/empty")).unwrap();
            fs::create_dir(&empty).unwrap();
            fs::write(tree.join("nested/data"), b"payload").unwrap();
            fs::write(tree.join(".hidden"), b"hidden").unwrap();
            let files = vec![tree.clone(), empty.clone(), path.clone()];
            let uploaded = server.upload("docs", &files, &c).unwrap();
            assert_eq!(uploaded.len(), 3);
            assert_eq!(c.snapshot().item, 3);
            let extra = tmp.path().join("other");
            fs::write(&extra, "new").unwrap();
            assert!(server.upload("docs", &[extra, tree], &c).is_err());
            let items = server.list("docs", &c).unwrap();
            assert!(!items.iter().any(|e| e.name == "other"));
            let selected: Vec<_> = items
                .into_iter()
                .filter(|e| e.name.starts_with(key))
                .collect();
            assert_eq!(selected.len(), 3);
            let dest = tempfile::tempdir().unwrap();
            let conflict = dest.path().join(path.file_name().unwrap());
            fs::write(&conflict, "existing").unwrap();
            assert!(server.download("docs", &selected, dest.path(), &c).is_err());
            assert_eq!(fs::read(&conflict).unwrap(), b"existing");
            assert_eq!(fs::read_dir(dest.path()).unwrap().count(), 1);
            fs::remove_file(conflict).unwrap();
            // Simulate a stale listing after other roots have already been copied.
            let mut changed = selected.clone();
            changed.iter_mut().find(|entry| !entry.is_dir).unwrap().size += 1;
            assert!(server.download("docs", &changed, dest.path(), &c).is_err());
            assert_eq!(fs::read_dir(dest.path()).unwrap().count(), 0);
            server.download("docs", &selected, dest.path(), &c).unwrap();
            let out = dest.path().join(format!("{key} folder"));
            assert!(out.join("nested/empty").is_dir());
            assert!(dest.path().join(format!("{key} empty")).is_dir());
            assert_eq!(fs::read(out.join("nested/data")).unwrap(), b"payload");
            assert_eq!(fs::read(out.join(".hidden")).unwrap(), b"hidden");
            assert_eq!(
                fs::read(dest.path().join(path.file_name().unwrap())).unwrap(),
                b"hello"
            );
            c.cancel();
            assert!(server.list("", &c).is_err());
            assert!(server.upload("docs", &files, &c).is_err());
            assert!(server.download("docs", &selected, dest.path(), &c).is_err());
        }
    }
}
