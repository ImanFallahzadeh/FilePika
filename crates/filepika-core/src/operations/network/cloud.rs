use super::{Command, Control, Deserialize, Path, PathBuf, common, execute, invalid, io};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider {
    GoogleDrive,
    OneDrive,
    Dropbox,
    S3,
}

impl Provider {
    pub const ALL: [Self; 4] = [Self::GoogleDrive, Self::OneDrive, Self::Dropbox, Self::S3];
    pub fn label(self) -> &'static str {
        match self {
            Self::GoogleDrive => "Google Drive",
            Self::OneDrive => "OneDrive",
            Self::Dropbox => "Dropbox",
            Self::S3 => "S3",
        }
    }
    pub fn backend(self) -> &'static str {
        match self {
            Self::GoogleDrive => "drive",
            Self::OneDrive => "onedrive",
            Self::Dropbox => "dropbox",
            Self::S3 => "s3",
        }
    }
}

// Only construct accounts from rclone's list of named, file-backed profiles.
// Tokens, keys and other configuration values never enter the UI.
#[derive(Clone)]
pub struct Account {
    exe: PathBuf,
    config: Option<PathBuf>,
    name: String,
    provider: Provider,
}
impl Account {
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn provider(&self) -> Provider {
        self.provider
    }
    pub(super) fn command(&self) -> Command {
        configured(&self.exe, self.config.as_deref())
    }
}

fn configured(exe: &Path, config: Option<&Path>) -> Command {
    let mut cmd = common(exe);
    if let Some(path) = config {
        cmd.arg("--config").arg(path);
    }
    cmd
}

pub fn accounts(exe: &Path, c: &Control) -> io::Result<Vec<Account>> {
    discover(exe, None, c)
}

fn discover(exe: &Path, config: Option<&Path>, c: &Control) -> io::Result<Vec<Account>> {
    if !exe.is_absolute() || !exe.is_file() {
        return Err(invalid("Install rclone for cloud storage"));
    }
    let mut cmd = configured(exe, config);
    cmd.args(["listremotes", "--json", "--source", "file"]);
    let data = execute(
        cmd,
        c,
        true,
        "Cannot list profiles. Check your default rclone config and rclone version.",
    )?;
    parse(exe, config, &data)
}

fn parse(exe: &Path, config: Option<&Path>, bytes: &[u8]) -> io::Result<Vec<Account>> {
    #[derive(Deserialize)]
    struct Profile {
        name: String,
        #[serde(rename = "type")]
        backend: String,
        source: String,
    }
    let profiles: Vec<Profile> =
        serde_json::from_slice(bytes).map_err(|_| invalid("Invalid rclone profile list"))?;
    let mut result = Vec::new();
    for profile in profiles {
        let Some(provider) = Provider::ALL
            .into_iter()
            .find(|p| p.backend() == profile.backend)
        else {
            continue;
        };
        let name = profile.name;
        if profile.source != "file"
            || name.trim().is_empty()
            || name.starts_with('-')
            || name
                .chars()
                .any(|c| c.is_control() || matches!(c, ':' | '/' | '\\' | ',' | '='))
            || (name.len() == 1 && name.as_bytes()[0].is_ascii_alphabetic())
        {
            continue;
        }
        result.push(Account {
            exe: exe.to_owned(),
            config: config.map(Path::to_owned),
            name,
            provider,
        });
    }
    result.sort_by_cached_key(|a| a.name.to_lowercase());
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::super::Remote;
    use super::*;
    use std::{
        fs,
        net::{TcpListener, TcpStream},
        process::Child,
        time::Duration,
    };

    #[test]
    fn only_supported_named_profiles_become_targets() {
        let data = br#"[
            {"name":"Work Drive","type":"drive","source":"file"},
            {"name":"Personal","type":"onedrive","source":"file"},
            {"name":"Backups","type":"s3","source":"file"},
            {"name":"Photos","type":"dropbox","source":"file"},
            {"name":"bad:remote","type":"s3","source":"file"},
            {"name":"C","type":"s3","source":"file"},
            {"name":"--config","type":"drive","source":"file"},
            {"name":"Ignored","type":"local","source":"file"},
            {"name":"Injected","type":"drive","source":"environment"}
        ]"#;
        let profiles = parse(Path::new("rclone"), None, data).unwrap();
        assert_eq!(profiles.len(), 4);
        for provider in Provider::ALL {
            let profile = profiles.iter().find(|a| a.provider() == provider).unwrap();
            let remote = Remote::cloud(profile.clone());
            assert_eq!(
                remote.target("demo/folder").unwrap(),
                format!("{}:demo/folder", profile.name())
            );
            assert!(remote.target("../bad").is_err());
            assert_eq!(remote.bucket_root(""), provider == Provider::S3);
        }
    }

    struct Server(Child);
    impl Drop for Server {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    #[test]
    #[ignore = "Set FILEPIKA_TEST_EXE to an absolute rclone path"]
    fn cloud_loopback() {
        let exe = PathBuf::from(std::env::var_os("FILEPIKA_TEST_EXE").unwrap());
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let storage = root.join("storage");
        fs::create_dir_all(storage.join("sample-bucket")).unwrap();
        let addr = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        let mut cmd = super::super::base(&exe);
        cmd.args([
            "serve",
            "s3",
            "--addr",
            &addr.to_string(),
            "--auth-key",
            "testuser,localonly",
        ])
        .arg(&storage);
        let mut server = Server(cmd.spawn().unwrap());
        for _ in 0..100 {
            assert!(server.0.try_wait().unwrap().is_none());
            if TcpStream::connect(addr).is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(40));
        }
        let config = root.join("test.conf");
        fs::write(&config,format!("[My Google]\ntype = drive\n[My One]\ntype = onedrive\n[My Dropbox]\ntype = dropbox\n[Storage]\ntype = s3\nprovider = Other\naccess_key_id = testuser\nsecret_access_key = localonly\nendpoint = http://{addr}\nregion = us-east-1\nforce_path_style = true\n")).unwrap();
        let c = Control::default();
        let profiles = discover(&exe, Some(&config), &c).unwrap();
        assert_eq!(profiles.len(), 4);
        let remote = Remote::cloud(
            profiles
                .into_iter()
                .find(|a| a.provider() == Provider::S3)
                .unwrap(),
        );
        let bucket = "sample-bucket";
        assert!(
            remote
                .list("", &c)
                .unwrap()
                .iter()
                .any(|i| i.name == bucket)
        );
        let folder = root.join("a folder");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("note.txt"), b"inside").unwrap();
        let file = root.join("photo.txt");
        fs::write(&file, b"outside").unwrap();
        let sources = [folder, file];
        assert!(remote.upload("", &sources, &c).is_err());
        remote.upload(bucket, &sources, &c).unwrap();
        assert!(remote.upload(bucket, &sources, &c).is_err());
        let items = remote.list(bucket, &c).unwrap();
        assert_eq!(items.len(), 2);
        let dest = root.join("downloads");
        fs::create_dir(&dest).unwrap();
        remote.download(bucket, &items, &dest, &c).unwrap();
        assert_eq!(fs::read(dest.join("a folder/note.txt")).unwrap(), b"inside");
        assert_eq!(fs::read(dest.join("photo.txt")).unwrap(), b"outside");
        assert!(remote.download(bucket, &items, &dest, &c).is_err());
    }
}
