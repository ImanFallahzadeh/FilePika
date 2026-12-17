use super::*;
use filepika_core::operations::network::{self as net, Item, Protocol, Remote};
use std::io;
#[cfg(unix)]
use std::path::Path;
use zeroize::{Zeroize, Zeroizing};

fn executable() -> io::Result<PathBuf> {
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

#[cfg(windows)]
fn drives() -> Vec<PathBuf> {
    use windows::{
        Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives},
        core::PCWSTR,
    };
    let mut paths = vec![];
    // GetLogicalDrives returns one bit per drive from A through Z.
    let mask = unsafe { GetLogicalDrives() };
    for i in 0..26 {
        if mask & (1 << i) != 0 {
            let root = format!("{}:\\", (b'A' + i) as char);
            let wide: Vec<_> = root.encode_utf16().chain([0]).collect();
            // DRIVE_REMOTE. The buffer stays valid during this synchronous call.
            if unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) } == 4 {
                paths.push(root.into())
            }
        }
    }
    paths
}
#[cfg(target_os = "linux")]
fn drives() -> Vec<PathBuf> {
    let mut paths = vec![];
    if let Ok(mounts) = std::fs::read_to_string("/proc/self/mounts") {
        for line in mounts.lines() {
            let mut columns = line.split_whitespace().skip(1);
            if let (
                Some(path),
                Some(
                    "cifs" | "smb3" | "nfs" | "nfs4" | "fuse.sshfs" | "fuse.rclone" | "davfs"
                    | "fuse.curlftpfs",
                ),
            ) = (columns.next(), columns.next())
            {
                paths.push(PathBuf::from(
                    path.replace("\\040", " ").replace("\\134", "\\"),
                ));
            }
        }
    }
    if let Some(dir) = dirs::runtime_dir() {
        paths.extend(subdirs(&dir.join("gvfs")))
    }
    paths.sort();
    paths.dedup();
    paths
}
#[cfg(target_os = "macos")]
fn drives() -> Vec<PathBuf> {
    subdirs(Path::new("/Volumes"))
}
#[cfg(unix)]
fn subdirs(root: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect()
}

struct Session {
    remote: Arc<Remote>,
    path: String,
    items: Vec<Item>,
}
pub(super) struct Panel {
    protocol: Option<Protocol>,
    inputs: [Prompt; 5],
    focus: usize,
    paths: Vec<PathBuf>,
    local: PathBuf,
    upload: Option<PathBuf>,
    session: Option<Session>,
    busy: Option<Arc<Control>>,
    message: String,
    error: bool,
}
impl Drop for Panel {
    fn drop(&mut self) {
        self.inputs[3].text.zeroize();
        if let Some(c) = &self.busy {
            c.cancel()
        }
    }
}
impl Panel {
    fn select(&mut self, protocol: Option<Protocol>) {
        self.inputs[3].text.zeroize();
        self.protocol = protocol;
        self.inputs = std::array::from_fn(|_| field(String::new()));
        if let Some(p) = protocol {
            self.inputs[1] = field(p.port().to_string());
        }
        self.focus = 0;
        self.message.clear();
        self.error = false;
    }
    fn note(&self) -> &str {
        if !self.message.is_empty() {
            return &self.message;
        }
        match self.protocol {
            None => "Open an absolute path in a new tab using your system credentials.",
            Some(Protocol::Sftp) => {
                "Requires a trusted key in ~/.ssh/known_hosts. Leave password blank for SSH agent."
            }
            Some(Protocol::Ftp) => {
                "FTP sends credentials and files in plain text. Prefer SFTP or explicit FTPS."
            }
            Some(Protocol::Ftps) => {
                "Explicit FTP over TLS. The server certificate must be trusted."
            }
            Some(Protocol::Smb) => {
                "Use DOMAIN\\user if needed. Start the path with the share name."
            }
        }
    }
}
enum Request {
    Connect,
    Open(PathBuf),
    List(String),
    Download(Item),
    Upload,
}
enum Outcome {
    Path(PathBuf),
    Listed(Session),
    Downloaded,
    Uploaded(Item),
}
impl Workspace {
    pub(in crate::panes) fn open_network(&mut self, cx: &mut Context<Self>) {
        if self.ops.running.is_some() || self.ops.network.is_some() {
            return;
        }
        let tab = self.panes[self.active].read(cx).current();
        let upload = if tab.marked.len() == 1 {
            let entry = tab.selected_entries()[0];
            (!entry.folder).then(|| entry.path.clone())
        } else {
            None
        };
        let local = tab.history.current().to_owned();
        self.ops.network = Some(Panel {
            protocol: None,
            inputs: std::array::from_fn(|_| field(String::new())),
            focus: 0,
            paths: vec![],
            local,
            upload,
            session: None,
            busy: None,
            message: String::new(),
            error: false,
        });
        let task = cx.background_spawn(async { drives() });
        cx.spawn(async move |this, cx| {
            let paths = task.await;
            let _ = this.update(cx, |s, cx| {
                if let Some(p) = &mut s.ops.network {
                    p.paths = paths;
                    cx.notify()
                }
            });
        })
        .detach();
        cx.notify();
    }
    pub(super) fn network_key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let p = self.ops.network.as_mut().unwrap();
        let k = &e.keystroke;
        if k.key == "escape" {
            if let Some(c) = &p.busy {
                c.cancel()
            } else {
                self.ops.network = None
            }
        } else if p.busy.is_none() && p.session.is_none() {
            match k.key.as_str() {
                "enter" if !e.is_held => self.request(Request::Connect, cx),
                "tab" if p.protocol.is_some() => {
                    p.focus = (p.focus + if k.modifiers.shift { 4 } else { 1 }) % 5
                }
                _ => {
                    p.inputs[p.focus].edit(k, cx);
                    p.message.clear();
                    p.error = false;
                }
            }
        } else if p.busy.is_none()
            && k.key == "f5"
            && let Some(session) = &p.session
        {
            let path = session.path.clone();
            self.request(Request::List(path), cx)
        }
        cx.notify()
    }
    fn request(&mut self, req: Request, cx: &mut Context<Self>) {
        let Some(p) = &mut self.ops.network else {
            return;
        };
        if p.busy.is_some() {
            return;
        }
        let c = Arc::new(Control::default());
        p.busy = Some(c.clone());
        p.error = false;
        p.message = match req {
            Request::Download(_) => "Downloading…",
            Request::Upload => "Uploading…",
            _ => "Connecting…",
        }
        .into();
        let protocol = p.protocol;
        let creds = if matches!(req, Request::Connect) {
            let password = Zeroizing::new(std::mem::take(&mut p.inputs[3].text));
            p.inputs[3].selection = 0..0;
            Some((p.inputs.each_ref().map(|v| v.text.clone()), password))
        } else {
            None
        };
        let session = p
            .session
            .as_ref()
            .map(|s| (s.remote.clone(), s.path.clone()));
        let upload = p.upload.clone();
        let local = p.local.clone();
        let readonly = archive_source(&local, cx).is_some();
        let task = cx.background_spawn(async move {
            let run = || -> io::Result<Outcome> {
                let listed = |remote: Arc<Remote>, path: String| {
                    let path = net::directory(&path)?;
                    let items = remote.list(&path, &c)?;
                    Ok(Outcome::Listed(Session {
                        remote,
                        path,
                        items,
                    }))
                };
                let open = |path: PathBuf| {
                    if !path.is_absolute() {
                        return Err(io::Error::other("Enter an absolute folder path"));
                    }
                    std::fs::read_dir(&path)?;
                    Ok(Outcome::Path(path))
                };
                match req {
                    Request::Open(path) => open(path),
                    Request::Connect => {
                        let ([host, port, user, _, path], password) = creds.unwrap();
                        let Some(protocol) = protocol else {
                            return open(host.into());
                        };
                        let remote = Remote::connect(
                            executable()?,
                            protocol,
                            &host,
                            &port,
                            &user,
                            &password,
                            dirs::home_dir().map(|p| p.join(".ssh/known_hosts")),
                        )?;
                        listed(Arc::new(remote), path)
                    }
                    Request::List(path) => listed(session.unwrap().0, path),
                    Request::Download(item) => {
                        if readonly {
                            return Err(io::Error::other("Choose a writable local folder first"));
                        }
                        let (remote, path) = session.unwrap();
                        remote.download(&path, &item, &local, &c)?;
                        Ok(Outcome::Downloaded)
                    }
                    Request::Upload => {
                        let (remote, path) = session.unwrap();
                        let file = upload.unwrap();
                        remote.upload(&path, &file, &c)?;
                        Ok(Outcome::Uploaded(Item {
                            name: file.file_name().unwrap().to_string_lossy().into_owned(),
                            size: std::fs::metadata(&file).map_or(-1, |m| m.len() as i64),
                            is_dir: false,
                        }))
                    }
                }
            };
            run()
        });
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |s, cx| {
                let Some(p) = &mut s.ops.network else { return };
                let cancelled = p.busy.take().unwrap().cancelled();

                match result {
                    Ok(Outcome::Path(path)) if !cancelled => {
                        s.ops.network = None;
                        s.panes[s.active].update(cx, |b, cx| b.new_tab(path, cx));
                    }
                    Ok(Outcome::Listed(session)) if !cancelled => {
                        p.inputs[3] = field(String::new());
                        p.message = format!("{} items", session.items.len());
                        p.session = Some(session);
                    }
                    Ok(Outcome::Downloaded) => {
                        s.ops.redo.clear();
                        p.message = "Downloaded to the active folder".into();
                        for pane in &s.panes {
                            pane.update(cx, |b, cx| {
                                for i in 0..b.tabs.len() {
                                    if b.tabs[i].history.current() == p.local {
                                        b.load_at(i, cx)
                                    }
                                }
                            });
                        }
                    }
                    Ok(Outcome::Uploaded(item)) => {
                        p.message = format!("Uploaded {}", item.name);
                        let items = &mut p.session.as_mut().unwrap().items;
                        items.push(item);
                        items.sort_by_cached_key(|e| (!e.is_dir, e.name.to_lowercase()));
                    }
                    _ if cancelled => p.message = "Cancelled".into(),
                    Err(e) => {
                        p.error = true;
                        p.message = e.to_string();
                    }
                    _ => (),
                }

                cx.notify();
            });
        })
        .detach();
    }
}

impl Workspace {
    pub(super) fn network_card(&self, t: Palette, cx: &mut Context<Self>) -> Option<Div> {
        let p = self.ops.network.as_ref()?;
        let busy = p.busy.is_some();
        let mut card = div()
            .w(px(620.))
            .rounded_xl()
            .bg(rgb(t.canvas))
            .border_1()
            .border_color(rgb(t.line))
            .shadow_lg()
            .p_4()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::BOLD)
                            .child("Network"),
                    )
                    .child(
                        button("network-close", if busy { "Cancel" } else { "Close" }, t).on_click(
                            cx.listener(|s, _, _, cx| {
                                if let Some(c) =
                                    s.ops.network.as_ref().and_then(|p| p.busy.as_ref())
                                {
                                    c.cancel()
                                } else {
                                    s.ops.network = None
                                }
                                cx.notify()
                            }),
                        ),
                    ),
            );
        if let Some(session) = &p.session {
            let path = session.path.clone();
            let mut tools = div().flex().items_center().gap_1();
            if !path.is_empty() && path != "/" {
                let parent = match path.rsplit_once('/') {
                    Some(("", _)) => "/",
                    Some((a, _)) => a,
                    None => "",
                }
                .to_owned();
                tools = tools.child(button("network-up", "Up", t).on_click(
                    cx.listener(move |s, _, _, cx| s.request(Request::List(parent.clone()), cx)),
                ));
            }
            tools = tools
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(rgb(t.accent))
                        .child(format!(
                            "{}  ·  {}  /  {}",
                            p.protocol.unwrap().label(),
                            p.inputs[0].text,
                            path
                        )),
                )
                .child(button("network-refresh", "Refresh", t).on_click(
                    cx.listener(move |s, _, _, cx| s.request(Request::List(path.clone()), cx)),
                ))
                .child(
                    button("network-disconnect", "Disconnect", t).when(!busy, |el| {
                        el.on_click(cx.listener(|s, _, _, cx| {
                            let p = s.ops.network.as_mut().unwrap();
                            p.session = None;
                            p.message.clear();
                            p.error = false;
                            p.focus = 3;
                            cx.notify()
                        }))
                    }),
                );
            let mut list = div()
                .id("remote-list")
                .h(px(194.))
                .overflow_y_scroll()
                .bg(rgb(t.rail))
                .rounded_md()
                .p_1();
            if session.items.is_empty() {
                list = list.child(div().p_3().child("Empty folder"))
            }
            for (i, item) in session.items.iter().enumerate() {
                let entry = item.clone();
                let dir = session.path.clone();
                let detail = if entry.is_dir {
                    "Open folder".into()
                } else {
                    format!("{}  ·  Download", view::bytes(entry.size.max(0) as u64))
                };
                list = list.child(
                    div()
                        .id(("remote-entry", i))
                        .h(px(34.))
                        .px_2()
                        .flex()
                        .items_center()
                        .rounded_md()
                        .hover(move |el| el.bg(rgb(t.hover)))
                        .cursor_pointer()
                        .child(div().flex_1().min_w_0().truncate().child(item.name.clone()))
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(if entry.is_dir { t.accent } else { t.muted }))
                                .child(detail),
                        )
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if entry.is_dir {
                                if let Ok(path) = net::join(&dir, &entry.name) {
                                    s.request(Request::List(path), cx)
                                }
                            } else {
                                s.request(Request::Download(entry.clone()), cx)
                            }
                        })),
                );
            }
            card = card.child(tools).child(list).child(
                div()
                    .text_xs()
                    .truncate()
                    .child(format!("Local folder  ·  {}", p.local.display())),
            );
            if let Some(path) = &p.upload {
                card = card.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            button("network-upload", "Upload", t)
                                .bg(rgb(t.active))
                                .text_color(rgb(t.accent))
                                .on_click(
                                    cx.listener(|s, _, _, cx| s.request(Request::Upload, cx)),
                                ),
                        )
                        .child(
                            div().flex_1().truncate().child(
                                path.file_name()
                                    .unwrap_or_default()
                                    .to_string_lossy()
                                    .into_owned(),
                            ),
                        ),
                );
            } else {
                card = card.child(
                    div()
                        .text_xs()
                        .text_color(rgb(t.muted))
                        .child("Select one local file before opening Network to upload it."),
                );
            }
        } else {
            let mut bar = div().flex().gap_1();
            for protocol in [
                None,
                Some(Protocol::Sftp),
                Some(Protocol::Ftps),
                Some(Protocol::Ftp),
                Some(Protocol::Smb),
            ] {
                let label = protocol.map_or("Drives", Protocol::label);
                bar = bar.child(
                    button(label, label, t)
                        .when(protocol == p.protocol, |el| {
                            el.bg(rgb(t.active)).text_color(rgb(t.accent))
                        })
                        .when(!busy, |el| {
                            el.on_click(cx.listener(move |s, _, _, cx| {
                                let p = s.ops.network.as_mut().unwrap();
                                if p.protocol != protocol {
                                    p.select(protocol);
                                    cx.notify()
                                }
                            }))
                        }),
                );
            }
            card = card.child(bar);
            let fields: &[&str] = if p.protocol.is_none() {
                &["Folder path"]
            } else {
                &["Host", "Port", "Username", "Password", "Remote path"]
            };
            for (i, label) in fields.iter().enumerate() {
                let input = &p.inputs[i];
                let focused = p.focus == i;
                let r = input.selection.clone();
                let display = |s: &str| {
                    if i == 3 {
                        "•".repeat(s.chars().count())
                    } else {
                        s.to_owned()
                    }
                };
                card = card.child(
                    div()
                        .flex()
                        .items_center()
                        .child(div().w(px(112.)).child(*label))
                        .child(
                            div()
                                .id(("network-field", i))
                                .debug_selector(move || format!("network-field-{i}"))
                                .h(px(34.))
                                .flex_1()
                                .min_w_0()
                                .px_2()
                                .flex()
                                .items_center()
                                .rounded_md()
                                .bg(rgb(t.surface))
                                .border_1()
                                .border_color(rgb(if focused { t.accent } else { t.line }))
                                .overflow_hidden()
                                .child(div().flex_shrink_0().child(display(&input.text[..r.start])))
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .when(focused, |el| {
                                            el.bg(rgb(t.accent))
                                                .text_color(rgb(t.canvas))
                                                .when(r.is_empty(), |el| el.w(px(2.)).h(px(18.)))
                                        })
                                        .child(display(&input.text[r.clone()])),
                                )
                                .child(div().flex_shrink_0().child(display(&input.text[r.end..])))
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    s.ops.network.as_mut().unwrap().focus = i;
                                    cx.notify()
                                })),
                        ),
                );
            }
            if p.protocol.is_none() {
                let mut folders = div()
                    .id("mounted-drives")
                    .h(px(142.))
                    .overflow_y_scroll()
                    .rounded_md()
                    .bg(rgb(t.rail))
                    .p_2();
                if p.paths.is_empty() {
                    folders = folders.child(div().p_2().text_color(rgb(t.muted)).child(
                        if cfg!(windows) {
                            r"No mapped drives found. Enter a UNC path such as \\server\share."
                        } else {
                            "No volumes detected. Enter a mount path or choose a protocol above."
                        },
                    ));
                }
                for (i, path) in p.paths.iter().cloned().enumerate() {
                    folders = folders.child(
                        div()
                            .id(("drive", i))
                            .h(px(32.))
                            .px_2()
                            .cursor_pointer()
                            .hover(move |el| el.bg(rgb(t.hover)))
                            .truncate()
                            .child(path.display().to_string())
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.request(Request::Open(path.clone()), cx)
                            })),
                    );
                }
                card = card.child(folders);
            }
            card = card.child(
                div().flex().justify_end().child(
                    button(
                        "network-connect",
                        if p.protocol.is_some() {
                            "Connect"
                        } else {
                            "Open in new tab"
                        },
                        t,
                    )
                    .bg(rgb(t.active))
                    .text_color(rgb(t.accent))
                    .on_click(cx.listener(|s, _, _, cx| s.request(Request::Connect, cx))),
                ),
            );
        }
        card = card.child(
            div()
                .text_xs()
                .text_color(rgb(if p.error { t.error } else { t.muted }))
                .child(p.note().to_owned()),
        );
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .bg(rgba(0x00000088))
                .flex()
                .items_center()
                .justify_center()
                .child(card),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Protocol, Workspace};
    use gpui::{Modifiers, TestAppContext, VisualTestContext};
    fn click(cx: &mut VisualTestContext, id: &'static str) {
        let pos = cx
            .debug_bounds(id)
            .unwrap_or_else(|| panic!("missing {id}"))
            .center();
        cx.simulate_click(pos, Modifiers::none());
        cx.run_until_parked();
    }
    #[gpui::test]
    fn network_dialog_and_drives(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("shared");
        std::fs::create_dir(&sub).unwrap();
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(dir.path().to_owned(), w, cx));
        cx.run_until_parked();
        click(cx, "network");
        click(cx, "SFTP");
        cx.simulate_keystrokes("a tab tab b tab c");
        ws.read_with(cx, |s, _| {
            let panel = s.ops.network.as_ref().unwrap();
            assert_eq!(panel.inputs[0].text, "a");
            assert_eq!(panel.inputs[1].text, "22");
            assert_eq!(panel.inputs[2].text, "b");
            assert_eq!(panel.inputs[3].text, "c");
        });
        for protocol in [Protocol::Ftp, Protocol::Ftps, Protocol::Smb] {
            click(cx, protocol.label());
            ws.read_with(cx, |s, _| {
                let p = s.ops.network.as_ref().unwrap();
                assert_eq!(p.inputs[1].text, protocol.port().to_string());
                assert!(p.inputs[3].text.is_empty());
            });
        }
        cx.simulate_keystrokes("escape ctrl-k");
        cx.run_until_parked();
        ws.update(cx, |s, _| {
            s.ops.network.as_mut().unwrap().inputs[0].text = sub.display().to_string()
        });
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        ws.read_with(cx, |s, cx| {
            assert!(s.ops.network.is_none());
            assert_eq!(s.panes[0].read(cx).current().history.current(), sub);
        });
        cx.simulate_keystrokes("ctrl-shift-p s m b enter");
        cx.run_until_parked();
        ws.read_with(cx, |s, _| assert!(s.ops.network.is_some()));
    }
}
