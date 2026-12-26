use super::*;
use filepika_core::operations::network::{self as net, Account, Item, Protocol, Provider, Remote};
use std::io;
#[cfg(unix)]
use std::path::Path;
use zeroize::{Zeroize, Zeroizing};

mod cloud;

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
    crate::drives::mapped_drives()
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

#[derive(Default)]
struct Selection {
    marked: std::collections::BTreeSet<usize>,
    anchor: Option<usize>,
}
impl Selection {
    fn select(&mut self, i: usize, toggle: bool, extend: bool) {
        if !toggle {
            self.marked.clear()
        }
        if extend {
            let a = *self.anchor.get_or_insert(i);
            self.marked.extend(a.min(i)..=a.max(i));
        } else {
            self.anchor = Some(i);
            if !self.marked.insert(i) {
                self.marked.remove(&i);
            }
        }
    }
    fn all(&mut self, n: usize) {
        self.marked = (0..n).collect();
        self.anchor = self.marked.first().copied();
    }
}
struct Session {
    selection: Selection,
    remote: Arc<Remote>,
    path: String,
    items: Vec<Item>,
}
pub(super) struct Panel {
    protocol: Option<Protocol>,
    cloud: Option<cloud::Cloud>,
    inputs: [Prompt; 5],
    focus: usize,
    paths: Vec<PathBuf>,
    local: PathBuf,
    upload: Vec<PathBuf>,
    total: usize,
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
        self.cloud = None;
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
        if let Some(cloud) = &self.cloud {
            return if cloud.provider == Provider::S3 {
                "Open a bucket or enter bucket/prefix before selecting a profile."
            } else {
                "Choose a profile to connect. The starting folder is optional."
            };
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
    Discover,
    Cloud(Account),
    Connect,
    Open(PathBuf),
    List(String),
    Download,
    Upload,
}
enum Outcome {
    Profiles(Vec<Account>),
    Path(PathBuf),
    Listed(Session),
    Downloaded,
    Uploaded(Vec<Item>),
}
impl Workspace {
    pub(in crate::panes) fn open_network(&mut self, cx: &mut Context<Self>) {
        if self.ops.running.is_some() || self.ops.network.is_some() {
            return;
        }
        let tab = self.panes[self.active].read(cx).current();
        let upload = tab.selected_paths();
        let local = tab.history.current().to_owned();
        self.ops.network = Some(Panel {
            protocol: None,
            cloud: None,
            inputs: std::array::from_fn(|_| field(String::new())),
            focus: 0,
            paths: vec![],
            local,
            upload,
            total: 0,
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
                "enter" if !e.is_held && p.cloud.is_some() => {
                    let cloud = p.cloud.as_ref().unwrap();
                    let mut matches = cloud
                        .accounts
                        .iter()
                        .filter(|a| a.provider() == cloud.provider);
                    if let Some(account) = matches.next().cloned()
                        && matches.next().is_none()
                    {
                        self.request(Request::Cloud(account), cx)
                    } else {
                        p.message = "Select a profile from the list.".into();
                    }
                }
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
            && let Some(session) = &mut p.session
        {
            match k.key.as_str() {
                "a" if k.modifiers.control || k.modifiers.platform => {
                    session.selection.all(session.items.len())
                }
                "f5" => {
                    let path = session.path.clone();
                    self.request(Request::List(path), cx)
                }
                "enter" if !e.is_held && !session.selection.marked.is_empty() => {
                    let selected = &session.selection.marked;
                    let item = &session.items[*selected.first().unwrap()];
                    if selected.len() == 1 && item.is_dir {
                        if let Ok(path) = net::join(&session.path, &item.name) {
                            self.request(Request::List(path), cx)
                        }
                    } else {
                        self.request(Request::Download, cx)
                    }
                }
                _ => (),
            }
        }
        cx.notify()
    }
    fn mark_remote(&mut self, i: usize, toggle: bool, extend: bool, cx: &mut Context<Self>) {
        let p = self.ops.network.as_mut().unwrap();
        if p.busy.is_some() {
            return;
        }
        let session = p.session.as_mut().unwrap();
        session.selection.select(i, toggle, extend);
        p.message = format!("{} items", session.items.len());
        p.error = false;
        cx.notify()
    }
    fn request(&mut self, req: Request, cx: &mut Context<Self>) {
        let Some(p) = &mut self.ops.network else {
            return;
        };
        if p.busy.is_some() {
            return;
        }
        let mut downloads = Vec::new();
        p.total = match req {
            Request::Download => {
                let session = p.session.as_ref().unwrap();
                downloads = session
                    .selection
                    .marked
                    .iter()
                    .map(|&i| session.items[i].clone())
                    .collect();
                if downloads.is_empty() {
                    return;
                }
                downloads.len()
            }
            Request::Upload => p.upload.len(),
            _ => 0,
        };
        let c = Arc::new(Control::default());
        if p.total > 0 {
            Self::poll_progress(&c, cx);
        }
        let is_download = matches!(req, Request::Download);
        let is_upload = matches!(req, Request::Upload);
        p.busy = Some(c.clone());
        p.error = false;
        p.message = match req {
            Request::Discover => "Reading cloud profiles…",
            Request::Download => "Downloading…",
            Request::Upload => "Uploading…",
            _ => "Connecting…",
        }
        .into();
        let protocol = p.protocol;
        let start_path = p.inputs[0].text.trim_matches('/').to_owned();
        if let Request::Cloud(account) = &req
            && let Some(cloud) = &mut p.cloud
        {
            cloud.connected = account.name().to_owned();
        }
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
                        selection: Selection::default(),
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
                    Request::Discover => net::accounts(&executable()?, &c).map(Outcome::Profiles),
                    Request::Cloud(account) => listed(Arc::new(Remote::cloud(account)), start_path),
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
                    Request::Download => {
                        if readonly {
                            return Err(io::Error::other("Choose a writable local folder first"));
                        }
                        let (remote, path) = session.unwrap();
                        remote.download(&path, &downloads, &local, &c)?;
                        Ok(Outcome::Downloaded)
                    }
                    Request::Upload => {
                        let (remote, path) = session.unwrap();
                        remote.upload(&path, &upload, &c).map(Outcome::Uploaded)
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
                    Ok(Outcome::Profiles(accounts)) if !cancelled => {
                        if let Some(cloud) = &mut p.cloud {
                            cloud.accounts = accounts;
                        }
                        p.message.clear();
                    }
                    Ok(Outcome::Path(path)) if !cancelled => {
                        s.ops.network = None;
                        s.panes[s.active].update(cx, |b, cx| b.new_tab(path, cx));
                        cx.notify();
                        return;
                    }
                    Ok(Outcome::Listed(session)) if !cancelled => {
                        p.inputs[3] = field(String::new());
                        p.message = format!("{} items", session.items.len());
                        p.session = Some(session);
                    }
                    Ok(Outcome::Downloaded) => {
                        s.ops.redo.clear();
                        p.message = format!("Download complete  ·  {} selected", p.total);
                        p.session.as_mut().unwrap().selection = Selection::default();
                    }
                    Ok(Outcome::Uploaded(items)) => {
                        p.message = format!("Upload complete  ·  {} selected", items.len());
                        let session = p.session.as_mut().unwrap();
                        let selected: std::collections::HashSet<_> = session
                            .selection
                            .marked
                            .iter()
                            .map(|&i| session.items[i].name.clone())
                            .collect();
                        session.items.extend(items);
                        session
                            .items
                            .sort_by_cached_key(|e| (!e.is_dir, e.name.to_lowercase()));
                        session.selection.marked = session
                            .items
                            .iter()
                            .enumerate()
                            .filter_map(|(i, e)| selected.contains(&e.name).then_some(i))
                            .collect();
                        session.selection.anchor = None;
                    }
                    _ if cancelled => {
                        p.message = if is_upload {
                            "Cancelled. Refresh to check for partial uploads."
                        } else {
                            "Cancelled"
                        }
                        .into()
                    }
                    Err(e) => {
                        p.error = true;
                        p.message = if is_upload {
                            format!("{e} Refresh to check the server.")
                        } else {
                            e.to_string()
                        };
                    }
                    _ => (),
                }
                if is_download {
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
                            .child("Network & Cloud"),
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
            let bucket_root = session.remote.bucket_root(&path);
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
                            p.cloud
                                .as_ref()
                                .map(|c| c.provider.label())
                                .or_else(|| p.protocol.map(Protocol::label))
                                .unwrap_or_default(),
                            p.cloud.as_ref().map_or(&p.inputs[0].text, |c| &c.connected),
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
                            p.focus = if p.cloud.is_some() { 0 } else { 3 };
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
                let selected = session.selection.marked.contains(&i);
                let mut row = div()
                    .id(("remote-entry", i))
                    .debug_selector(move || format!("remote-entry-{i}"))
                    .h(px(34.))
                    .px_2()
                    .flex()
                    .gap_2()
                    .items_center()
                    .rounded_md()
                    .when(selected, |el| el.bg(rgb(t.active)))
                    .when(!selected, |el| el.hover(move |el| el.bg(rgb(t.hover))))
                    .cursor_pointer()
                    .child(
                        div()
                            .id(("remote-check", i))
                            .w(px(18.))
                            .h(px(18.))
                            .rounded_sm()
                            .border_1()
                            .border_color(rgb(if selected { t.accent } else { t.muted }))
                            .when(selected, |el| {
                                el.bg(rgb(t.accent))
                                    .text_color(rgb(t.canvas))
                                    .text_center()
                                    .text_xs()
                                    .child("✓")
                            })
                            .on_click(cx.listener(move |s, e: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                s.mark_remote(i, true, e.modifiers().shift, cx)
                            })),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(item.name.clone()));
                if item.is_dir {
                    let dest = net::join(&session.path, &item.name).unwrap();
                    row = row.child(
                        div()
                            .id(("remote-open", i))
                            .px_2()
                            .text_xs()
                            .text_color(rgb(t.accent))
                            .child("Open folder  ›")
                            .on_click(cx.listener(move |s, _, _, cx| {
                                cx.stop_propagation();
                                s.request(Request::List(dest.clone()), cx)
                            })),
                    );
                } else {
                    row = row.child(
                        div()
                            .text_xs()
                            .text_color(rgb(t.muted))
                            .child(view::bytes(item.size.max(0) as u64)),
                    );
                }
                let folder = item.is_dir;
                list = list.child(row.on_click(cx.listener(move |s, e: &ClickEvent, _, cx| {
                    let m = e.modifiers();
                    if e.click_count() == 2 && folder && !(m.control || m.platform || m.shift) {
                        let session = s.ops.network.as_ref().unwrap().session.as_ref().unwrap();
                        if let Ok(path) = net::join(&session.path, &session.items[i].name) {
                            s.request(Request::List(path), cx)
                        }
                    } else {
                        s.mark_remote(i, m.control || m.platform, m.shift, cx)
                    }
                })));
            }
            let count = session.selection.marked.len();
            let all = count > 0 && count == session.items.len();
            let actions = div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    button("network-all", if all { "Clear" } else { "Select all" }, t).when(
                        !busy,
                        |el| {
                            el.on_click(cx.listener(move |s, _, _, cx| {
                                let session =
                                    s.ops.network.as_mut().unwrap().session.as_mut().unwrap();
                                session
                                    .selection
                                    .all(if all { 0 } else { session.items.len() });
                                cx.notify()
                            }))
                        },
                    ),
                )
                .child(
                    button("network-download", "Download", t)
                        .bg(rgb(t.active))
                        .text_color(rgb(t.accent))
                        .when(count == 0 || busy, |el| el.opacity(0.45))
                        .when(count > 0 && !busy, |el| {
                            el.on_click(cx.listener(|s, _, _, cx| s.request(Request::Download, cx)))
                        }),
                )
                .child(div().text_xs().flex_1().child(format!("{count} remote")))
                .child(div().text_xs().child(format!("{} local", p.upload.len())))
                .child(
                    button("network-upload", "Upload", t)
                        .bg(rgb(t.active))
                        .text_color(rgb(t.accent))
                        .when(p.upload.is_empty() || busy || bucket_root, |el| {
                            el.opacity(0.45)
                        })
                        .when(!p.upload.is_empty() && !busy && !bucket_root, |el| {
                            el.on_click(cx.listener(|s, _, _, cx| s.request(Request::Upload, cx)))
                        }),
                );
            card = card.child(tools).child(list).child(actions).child(
                div()
                    .text_xs()
                    .truncate()
                    .child(format!("Local folder  ·  {}", p.local.display())),
            );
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
                        .when(protocol == p.protocol && p.cloud.is_none(), |el| {
                            el.bg(rgb(t.active)).text_color(rgb(t.accent))
                        })
                        .when(!busy, |el| {
                            el.on_click(cx.listener(move |s, _, _, cx| {
                                let p = s.ops.network.as_mut().unwrap();
                                if p.protocol != protocol || p.cloud.is_some() {
                                    p.select(protocol);
                                    cx.notify()
                                }
                            }))
                        }),
                );
            }
            bar = bar.child(
                button("network-cloud", "Cloud", t)
                    .when(p.cloud.is_some(), |b| {
                        b.bg(rgb(t.active)).text_color(rgb(t.accent))
                    })
                    .when(!busy, |b| {
                        b.on_click(cx.listener(|s, _, _, cx| s.open_cloud(cx)))
                    }),
            );
            card = card.child(bar);
            if let Some(cloud) = &p.cloud {
                card = card.child(cloud.providers(t, busy, cx));
            }
            let fields: &[&str] = if let Some(cloud) = &p.cloud {
                if cloud.provider == Provider::S3 {
                    &["Bucket / prefix"]
                } else {
                    &["Start folder"]
                }
            } else if p.protocol.is_none() {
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
            if let Some(cloud) = &p.cloud {
                card = card.child(cloud.profiles(t, busy, cx));
            } else {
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
        }
        card = card.child(
            div()
                .text_xs()
                .text_color(rgb(if p.error { t.error } else { t.muted }))
                .truncate()
                .child(
                    if let Some(c) = &p.busy
                        && p.total > 0
                    {
                        let progress = c.snapshot();
                        if c.cancelled() {
                            "Cancelling…".to_string()
                        } else if progress.item == 0 {
                            format!("Checking {} selected items…", p.total)
                        } else {
                            format!(
                                "{}  {}/{}  ·  {}",
                                p.message, progress.item, p.total, progress.name
                            )
                        }
                    } else {
                        p.note().to_owned()
                    },
                ),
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
    fn mixed_local_and_remote_selection(cx: &mut TestAppContext) {
        use super::{Item, Remote, Session};
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("folder")).unwrap();
        let file = dir.path().join("file");
        std::fs::write(&file, "sample").unwrap();
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(dir.path().to_owned(), w, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("ctrl-a ctrl-k");
        cx.run_until_parked();
        ws.update(cx, |s, cx| {
            let p = s.ops.network.as_mut().unwrap();
            assert_eq!(p.upload.len(), 2);
            assert!(p.upload.contains(&file));
            assert!(p.upload.contains(&dir.path().join("folder")));
            // UI-only fixture. No network requests are issued.
            let remote = Remote::connect(
                std::env::current_exe().unwrap(),
                Protocol::Sftp,
                "example.invalid",
                "22",
                "user",
                "",
                Some(file),
            )
            .unwrap();
            p.protocol = Some(Protocol::Sftp);
            p.session = Some(Session {
                selection: Default::default(),
                remote: std::sync::Arc::new(remote),
                path: String::new(),
                items: (0..4)
                    .map(|i| Item {
                        name: format!("entry-{i}"),
                        is_dir: i == 0,
                        size: 0,
                    })
                    .collect(),
            });
            cx.notify()
        });
        cx.run_until_parked();
        click(cx, "remote-entry-0");
        let pos = cx.debug_bounds("remote-entry-2").unwrap().center();
        cx.simulate_click(
            pos,
            Modifiers {
                shift: true,
                ..Default::default()
            },
        );
        cx.run_until_parked();
        let pos = cx.debug_bounds("remote-entry-1").unwrap().center();
        cx.simulate_click(
            pos,
            Modifiers {
                control: true,
                ..Default::default()
            },
        );
        cx.run_until_parked();
        let selected = |cx: &VisualTestContext| {
            ws.read_with(cx, |s, _| {
                s.ops
                    .network
                    .as_ref()
                    .unwrap()
                    .session
                    .as_ref()
                    .unwrap()
                    .selection
                    .marked
                    .iter()
                    .copied()
                    .collect::<Vec<_>>()
            })
        };
        assert_eq!(selected(cx), vec![0, 2]);
        cx.simulate_keystrokes("ctrl-a");
        cx.run_until_parked();
        assert_eq!(selected(cx), vec![0, 1, 2, 3]);
        click(cx, "network-all");
        assert!(selected(cx).is_empty());
    }
    #[gpui::test]
    fn cloud_switches_clear_the_previous_fields(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(dir.path().to_owned(), w, cx));
        cx.simulate_keystrokes("ctrl-shift-k");
        cx.run_until_parked();
        for provider in super::Provider::ALL {
            click(cx, provider.label());
            ws.read_with(cx, |s, _| {
                let p = s.ops.network.as_ref().unwrap();
                assert_eq!(p.cloud.as_ref().unwrap().provider, provider);
                assert!(p.inputs[0].text.is_empty());
            });
            cx.simulate_keystrokes("a");
        }
        click(cx, "SFTP");
        ws.read_with(cx, |s, _| {
            let p = s.ops.network.as_ref().unwrap();
            assert!(p.cloud.is_none());
            assert_eq!(p.protocol, Some(Protocol::Sftp));
            assert!(p.inputs[0].text.is_empty());
        });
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
