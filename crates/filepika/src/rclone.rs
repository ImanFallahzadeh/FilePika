use std::{io, path::PathBuf};

#[derive(Clone, Default)]
pub struct Tool {
    // One private copy per window. Workers and the setup terminal keep their
    // own references so closing the network panel cannot remove a running tool.
    #[cfg(bundled_rclone)]
    dir: std::sync::Arc<std::sync::Mutex<Option<tempfile::TempDir>>>,
}

impl Tool {
    #[cfg(bundled_rclone)]
    pub fn executable(&self) -> io::Result<PathBuf> {
        let mut slot = self.dir.lock().unwrap();
        let name = format!("rclone{}", std::env::consts::EXE_SUFFIX);
        if let Some(dir) = slot.as_ref() {
            return Ok(dir.path().join(name));
        }
        let cache = dirs::cache_dir()
            .filter(|p| p.is_absolute())
            .ok_or_else(|| io::Error::other("Missing user cache directory"))?
            .join("FilePika");
        let dir = extract(
            &cache,
            include_bytes!(env!("FILEPIKA_RCLONE_ARCHIVE")),
            env!("FILEPIKA_RCLONE_ROOT"),
            &name,
        )?;
        let path = dir.path().join(name);
        *slot = Some(dir);
        Ok(path)
    }

    #[cfg(not(bundled_rclone))]
    pub fn executable(&self) -> io::Result<PathBuf> {
        let program = if cfg!(windows) {
            "rclone.exe"
        } else {
            "rclone"
        };
        let private = dirs::data_local_dir().map(|p| p.join("FilePika/bin"));
        let paths = std::env::var_os("PATH").unwrap_or_default();
        private
            .into_iter()
            .chain(std::env::split_paths(&paths))
            .chain([
                PathBuf::from("/opt/homebrew/bin"),
                PathBuf::from("/usr/local/bin"),
            ])
            .filter(|dir| dir.is_absolute())
            .map(|dir| dir.join(program))
            .find(|path| path.is_file())
            .ok_or_else(|| {
                io::Error::other(
                    "Install rclone on PATH and restart FilePika. Mounted drives work without it.",
                )
            })
    }
}

#[cfg(any(bundled_rclone, test))]
fn extract(
    cache: &std::path::Path,
    data: &[u8],
    root: &str,
    name: &str,
) -> io::Result<tempfile::TempDir> {
    #[cfg(unix)]
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let mut zip = zip::ZipArchive::new(io::Cursor::new(data))?;
    let mut entry = zip.by_name(&format!("{root}/{name}"))?;
    std::fs::create_dir_all(cache)?;
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    builder.permissions(std::fs::Permissions::from_mode(0o700));
    let dir = builder.prefix("rclone-").tempdir_in(cache)?;
    let mut options = std::fs::OpenOptions::new();
    #[cfg(unix)]
    options.mode(0o700);
    let mut output = options
        .write(true)
        .create_new(true)
        .open(dir.path().join(name))?;
    io::copy(&mut entry, &mut output)?;
    std::fs::write(
        dir.path().join("rclone-LICENSE.txt"),
        include_bytes!("../../../packaging/rclone-LICENSE.txt"),
    )?;
    Ok(dir)
}

#[cfg(bundled_rclone)]
pub fn check() -> io::Result<()> {
    let tool = Tool::default();
    let exe = tool.executable()?;
    let out = std::process::Command::new(&exe)
        .args([
            "--config",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
            "version",
        ])
        .output()?;
    let version = String::from_utf8_lossy(&out.stdout);
    let arch = if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "amd64"
    };
    if !out.status.success()
        || !version.starts_with("rclone v1.76.1")
        || !version.contains(&format!("os/arch: {arch}"))
    {
        return Err(io::Error::other(
            "Unexpected rclone version or architecture",
        ));
    }
    let tmp = tempfile::tempdir()?;
    let config = tmp.path().join("profiles.conf");
    std::fs::write(&config, "[FilePikaTest]\ntype = drive\n")?;
    let profiles = std::process::Command::new(tool.executable()?)
        .arg("--config")
        .arg(config)
        .args(["listremotes", "--json", "--source", "file"])
        .output()?;
    if !profiles.status.success()
        || !String::from_utf8_lossy(&profiles.stdout).contains("FilePikaTest")
    {
        return Err(io::Error::other("Could not read an offline test profile"));
    }
    println!("{version}");
    Ok(())
}

#[cfg(test)]
#[test]
fn extracts_only_the_named_tool_in_a_private_directory() {
    use std::io::Write;
    let mut writer = zip::ZipWriter::new(io::Cursor::new(Vec::new()));
    for path in ["release/rclone", "release/rclone.conf"] {
        writer
            .start_file(path, zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(b"tool").unwrap();
    }
    let data = writer.finish().unwrap().into_inner();
    let cache = tempfile::tempdir().unwrap();
    assert!(extract(cache.path(), &data, "wrong", "rclone").is_err());
    let dir = extract(cache.path(), &data, "release", "rclone").unwrap();
    let path = dir.path().join("rclone");
    assert_eq!(std::fs::read(&path).unwrap(), b"tool");
    assert!(!dir.path().join("rclone.conf").exists());
    assert!(dir.path().join("rclone-LICENSE.txt").is_file());
    drop(dir);
    assert!(!path.exists());
}
