use super::{Control, child, invalid, metadata};
use serde::Deserialize;
use std::{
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

pub struct Remote {
    exe: PathBuf,
    protocol: Protocol,
    host: String,
    port: u16,
    user: String,
    password: Zeroizing<String>,
    known_hosts: Option<PathBuf>,
}

fn base(exe: &Path) -> Command {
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
        "--config",
        if cfg!(windows) { "NUL" } else { "/dev/null" },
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
        Ok(Self {
            exe,
            protocol,
            host: host.into(),
            port,
            user: user.into(),
            password,
            known_hosts,
        })
    }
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
    fn run(&self, mut cmd: Command, c: &Control, listing: bool) -> io::Result<Vec<u8>> {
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
            let hint = match self.protocol {
                Protocol::Sftp => "Check server, login, path and trusted SSH host key.",
                Protocol::Ftps => "Check login, path, TLS certificate and explicit FTPS support.",
                _ => "Check server, login, path and permissions.",
            };
            return Err(io::Error::other(format!(
                "{} failed. {hint}",
                self.protocol.label()
            )));
        }
        Ok(output)
    }
    pub fn list(&self, path: &str, c: &Control) -> io::Result<Vec<Item>> {
        let mut cmd = self.command();
        cmd.arg("lsjson")
            .arg("--no-modtime")
            .arg("--no-mimetype")
            .arg(format!("filepika:{}", directory(path)?));
        let data = self.run(cmd, c, true)?;
        let mut items: Vec<Item> =
            serde_json::from_slice(&data).map_err(|_| invalid("Invalid directory listing"))?;
        for item in &items {
            component(&item.name)?;
        }
        items.sort_by_cached_key(|e| (!e.is_dir, e.name.to_lowercase()));
        Ok(items)
    }
    pub fn download(
        &self,
        path: &str,
        item: &Item,
        local: &Path,
        c: &Control,
    ) -> io::Result<PathBuf> {
        if item.is_dir {
            return Err(invalid("Choose a file"));
        }
        let source = join(path, &item.name)?;
        let target = child(local, &item.name)?;
        if target.try_exists()? {
            return Err(invalid("Local name already exists"));
        }
        let stage = tempfile::tempdir_in(local)?;
        let file = stage.path().join("download");
        let mut cmd = self.command();
        cmd.arg("copyto")
            .arg(format!("filepika:{source}"))
            .arg(&file);
        self.run(cmd, c, false)?;
        let meta = metadata(&file)?;
        if !meta.is_file() || (item.size >= 0 && meta.len() != item.size as u64) {
            return Err(invalid("Download size changed"));
        }
        c.check()?;
        renamore::rename_exclusive(&file, &target)?;
        Ok(target)
    }
    pub fn upload(&self, path: &str, local: &Path, c: &Control) -> io::Result<()> {
        if !local.is_absolute() || !metadata(local)?.is_file() {
            return Err(invalid("Choose a regular file"));
        }
        let name = local
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| invalid("Invalid local name"))?;
        let dest = join(path, name)?;
        if self
            .list(path, c)?
            .iter()
            .any(|item| item.name.eq_ignore_ascii_case(name))
        {
            return Err(invalid("Remote name already exists"));
        }
        let mut cmd = self.command();
        cmd.args(["copyto", "--immutable"])
            .arg(local)
            .arg(format!("filepika:{dest}"));
        self.run(cmd, c, false).map(|_| ())
    }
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
            let remote = Remote {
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
            };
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
            server.upload("docs", &path, &c).unwrap();
            assert!(server.upload("docs", &path, &c).is_err());
            let file = server
                .list("docs", &c)
                .unwrap()
                .into_iter()
                .find(|e| e.name == path.file_name().unwrap().to_str().unwrap())
                .unwrap();
            assert!(server.download("docs", &file, tmp.path(), &c).is_err());
            std::fs::remove_file(&path).unwrap();
            server.download("docs", &file, tmp.path(), &c).unwrap();
            assert_eq!(std::fs::read(path).unwrap(), b"hello");
            c.cancel();
            assert!(server.list("", &c).is_err());
        }
    }
}
