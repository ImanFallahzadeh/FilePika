use std::path::PathBuf;

pub struct Tools {
    #[cfg(bundled_media)]
    dir: tempfile::TempDir,
}

impl Tools {
    pub fn new() -> std::io::Result<Self> {
        #[cfg(bundled_media)]
        {
            let cache = dirs::cache_dir()
                .filter(|p| p.is_absolute())
                .ok_or_else(|| std::io::Error::other("No user cache directory for Media tools"))?
                .join("FilePika");
            std::fs::create_dir_all(&cache)?;
            let dir = extract(
                &cache,
                include_bytes!(env!("FILEPIKA_FFMPEG")),
                include_bytes!(env!("FILEPIKA_FFPROBE")),
            )?;
            Ok(Self { dir })
        }
        #[cfg(not(bundled_media))]
        Ok(Self {})
    }

    #[cfg(bundled_media)]
    pub fn path(&self, name: &str) -> Result<PathBuf, String> {
        Ok(self
            .dir
            .path()
            .join(format!("{name}{}", std::env::consts::EXE_SUFFIX)))
    }

    #[cfg(not(bundled_media))]
    pub fn path(&self, name: &str) -> Result<PathBuf, String> {
        Self::system_path(name)
    }

    pub fn system_path(name: &str) -> Result<PathBuf, String> {
        let exe = format!("{name}{}", std::env::consts::EXE_SUFFIX);
        let path = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .chain(
                ["/usr/bin", "/usr/local/bin", "/opt/homebrew/bin"]
                    .map(PathBuf::from)
                    .into_iter()
                    .filter(|_| cfg!(unix)),
            )
            .filter(|dir| dir.is_absolute())
            .map(|dir| dir.join(&exe))
            .find(|p| p.is_file())
            .ok_or("Install FFmpeg and FFprobe on PATH or use FilePika Media.")?;

        Ok(path)
    }
}

// Keep the directory alive until both decoders have stopped. Never reuse a
// cached executable or search PATH for a missing part of a Media build.
#[cfg(any(bundled_media, test))]
fn extract(
    cache: &std::path::Path,
    ffmpeg: &[u8],
    ffprobe: &[u8],
) -> std::io::Result<tempfile::TempDir> {
    use std::io::Write;
    #[cfg(unix)]
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    builder.permissions(std::fs::Permissions::from_mode(0o700));
    let dir = builder.prefix("media-").tempdir_in(cache)?;
    for (name, data) in [("ffmpeg", ffmpeg), ("ffprobe", ffprobe)] {
        let path = dir
            .path()
            .join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
        let mut options = std::fs::OpenOptions::new();
        #[cfg(unix)]
        options.mode(0o700);
        options
            .write(true)
            .create_new(true)
            .open(path)?
            .write_all(data)?;
    }
    Ok(dir)
}

#[cfg(test)]
#[test]
fn private_tools_do_not_reuse_existing_files() {
    let cache = tempfile::tempdir().unwrap();
    let a = extract(cache.path(), b"video", b"metadata").unwrap();
    let b = extract(cache.path(), b"other", b"probe").unwrap();
    assert_ne!(a.path(), b.path());
    for (name, bytes) in [("ffmpeg", "video"), ("ffprobe", "metadata")] {
        let path = a
            .path()
            .join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
        assert_eq!(std::fs::read_to_string(path).unwrap(), bytes);
    }
    let path = a.path().to_owned();
    drop(a);
    assert!(!path.exists());
}
