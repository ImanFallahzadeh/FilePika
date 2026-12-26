#[cfg(bundled_git)]
use std::path::PathBuf;
use std::{io, process::Command};

#[derive(Clone, Default)]
pub struct Tool {
    #[cfg(bundled_git)]
    dir: std::sync::Arc<std::sync::Mutex<Option<tempfile::TempDir>>>,
}

impl Tool {
    #[cfg(bundled_git)]
    fn root(&self) -> io::Result<PathBuf> {
        let mut slot = self.dir.lock().unwrap();
        if let Some(dir) = slot.as_ref() {
            return Ok(dir.path().into());
        }
        let cache = dirs::cache_dir()
            .filter(|p| p.is_absolute())
            .ok_or_else(|| io::Error::other("Missing Git cache directory"))?
            .join("FilePika");
        std::fs::create_dir_all(&cache)?;
        let mut builder = tempfile::Builder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(std::fs::Permissions::from_mode(0o700));
        }
        let dir = builder.prefix("git-").tempdir_in(cache)?;
        let data = include_bytes!(env!("FILEPIKA_GIT_ARCHIVE"));
        let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(&data[..]));
        archive.unpack(dir.path())?;
        let root = dir.path().to_owned();
        std::fs::write(
            root.join("Git-COPYING"),
            include_bytes!("../../../../packaging/Git-COPYING"),
        )?;
        std::fs::write(
            root.join("Dugite-LICENSE.md"),
            include_bytes!("../../../../packaging/Dugite-LICENSE.md"),
        )?;
        *slot = Some(dir);
        Ok(root)
    }

    pub fn environment(&self) -> io::Result<Vec<(&'static str, std::ffi::OsString)>> {
        #[cfg(not(bundled_git))]
        return Ok(vec![]);
        #[cfg(bundled_git)]
        {
            let root = self.root()?;
            let base = if cfg!(windows) {
                root.join("mingw64")
            } else {
                root.clone()
            };
            let mut bins = vec![base.join("bin")];
            if cfg!(windows) {
                bins.push(root.join("usr/bin"));
            }
            bins.extend(
                std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
                    .filter(|p| p.is_absolute()),
            );
            Ok(vec![
                (
                    "PATH",
                    std::env::join_paths(bins).map_err(io::Error::other)?,
                ),
                (
                    "GIT_EXEC_PATH",
                    base.join("libexec/git-core").into_os_string(),
                ),
                (
                    "GIT_TEMPLATE_DIR",
                    base.join("share/git-core/templates").into_os_string(),
                ),
                (
                    "GIT_CONFIG_SYSTEM",
                    root.join("etc/gitconfig").into_os_string(),
                ),
            ])
        }
    }

    pub(super) fn command(&self) -> io::Result<Command> {
        #[cfg(bundled_git)]
        let path = self.root()?.join(if cfg!(windows) {
            "mingw64/bin/git.exe"
        } else {
            "bin/git"
        });
        #[cfg(not(bundled_git))]
        let path = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .filter(|p| p.is_absolute())
            .map(|p| p.join(format!("git{}", std::env::consts::EXE_SUFFIX)))
            .find(|p| p.is_file())
            .ok_or_else(|| io::Error::other("This development build needs Git on PATH."))?;
        let mut cmd = Command::new(path);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        for (key, _) in std::env::vars_os() {
            if key
                .to_string_lossy()
                .to_ascii_uppercase()
                .starts_with("GIT_")
            {
                cmd.env_remove(key);
            }
        }
        cmd.envs(self.environment()?)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_LITERAL_PATHSPECS", "1")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("LC_ALL", "C");
        Ok(cmd)
    }
}
