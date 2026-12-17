use super::*;
use std::{io, path::Path, process::Command as Process};

#[cfg(windows)]
fn command(dir: &Path) -> io::Result<Process> {
    use std::os::windows::process::CommandExt;
    let windows = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or_else(|| io::Error::other("Missing SystemRoot"))?;
    let mut cmd = Process::new(windows.join(r"System32\WindowsPowerShell\v1.0\powershell.exe"));
    // CREATE_NEW_CONSOLE. Never interpolate a folder name into shell instructions.
    cmd.args(["-NoLogo", "-NoProfile"])
        .current_dir(dir)
        .creation_flags(0x10);
    Ok(cmd)
}

#[cfg(target_os = "macos")]
fn command(dir: &Path) -> io::Result<Process> {
    let mut cmd = Process::new("/usr/bin/open");
    cmd.args(["-a", "Terminal"]).arg(dir);
    Ok(cmd)
}

#[cfg(target_os = "linux")]
fn command(dir: &Path) -> io::Result<Process> {
    for (name, flag) in [
        ("xdg-terminal-exec", None),
        ("x-terminal-emulator", None),
        ("gnome-terminal", Some("--working-directory")),
        ("konsole", Some("--workdir")),
        ("xfce4-terminal", Some("--working-directory")),
        ("kitty", Some("--directory")),
        ("alacritty", Some("--working-directory")),
        ("xterm", None),
    ] {
        for base in ["/usr/bin", "/usr/local/bin", "/bin"] {
            let path = Path::new(base).join(name);
            if path.is_file() {
                let mut cmd = Process::new(path);
                cmd.current_dir(dir);
                if let Some(flag) = flag {
                    cmd.arg(flag).arg(dir);
                }
                return Ok(cmd);
            }
        }
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        "No supported terminal found",
    ))
}

fn launch(dir: &Path) -> io::Result<()> {
    if !dir.is_dir() {
        return Err(io::Error::other("Folder unavailable"));
    }
    let mut cmd = command(dir)?;
    let mut child = cmd.spawn()?;
    // Reap long-lived terminal processes without blocking GPUI's executor.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}
impl Workspace {
    pub(super) fn terminal_folder(&self, selected: bool, cx: &App) -> Option<PathBuf> {
        let tab = self.panes[self.active].read(cx).current();
        let dir = if selected {
            let entries = tab.selected_entries();
            if entries.len() != 1 || !entries[0].folder {
                return None;
            }
            &entries[0].path
        } else {
            tab.history.current()
        };
        if archive_source(dir, cx).is_some() {
            return None;
        }
        Some(dir.to_owned())
    }
    pub(super) fn open_terminal(&mut self, selected: bool, cx: &mut Context<Self>) {
        self.ops.failed = false;
        let Some(dir) = self.terminal_folder(selected, cx) else {
            self.ops.status = "Terminal requires a local folder outside an archive".into();
            self.ops.failed = true;
            cx.notify();
            return;
        };
        // Directory checks may block on removable drives or network shares.
        let task = cx.background_spawn(async move { launch(&dir) });
        self.ops.status = "Starting terminal...".into();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |s, cx| {
                if s.ops.running.is_some() || s.ops.status != "Starting terminal..." {
                    return;
                }
                s.ops.failed = result.is_err();
                s.ops.status = match result {
                    Ok(()) => "Terminal launched".into(),
                    Err(e) => format!("Terminal failed: {e}"),
                };
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::command;
    #[test]
    fn folder_is_not_shell_code() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("a & b; $test (1)");
        std::fs::create_dir(&path).unwrap();
        let cmd = match command(&path) {
            Ok(cmd) => cmd,
            #[cfg(target_os = "linux")]
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
            Err(e) => panic!("{e}"),
        };
        assert!(std::path::Path::new(cmd.get_program()).is_absolute());
        assert!(
            cmd.get_current_dir() == Some(path.as_path()) || cmd.get_args().any(|arg| arg == path)
        );
        assert!(!cmd.get_args().any(|arg| arg == "-c" || arg == "-Command"));
    }
}
