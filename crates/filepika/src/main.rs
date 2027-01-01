#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
use filepika_core::{
    History, Listing,
    search::{LIMIT, Query, Sort},
};
use gpui::{prelude::*, *};
use std::{ops::Range, path::PathBuf};

mod assistant;
mod content;
mod conversion;
mod drives;
mod gallery;
mod git;
mod library;
mod llm;
mod media_tools;
mod rclone;
mod recovery;
mod share;
mod storage;
mod updater;
use filepika_core::operations::archive;
#[derive(Default)]
struct ArchiveViews(Vec<(tempfile::TempDir, PathBuf)>);
impl Global for ArchiveViews {}
fn archive_source<'a>(path: &std::path::Path, cx: &'a App) -> Option<&'a std::path::Path> {
    cx.try_global::<ArchiveViews>()?
        .0
        .iter()
        .find(|(temp, _)| path.starts_with(temp.path()))
        .map(|(_, source)| source.as_path())
}

fn display_path<'a>(path: &'a std::path::Path, cx: &'a App) -> &'a std::path::Path {
    if let Some(source) = archive_source(path, cx)
        && !path
            .parent()
            .is_some_and(|p| archive_source(p, cx).is_some())
    {
        return source;
    }
    path
}

mod native;
#[cfg(windows)]
mod windows_shell;
use library::{Library, Saved, Section};
mod panes;
mod tabs;
use panes::{PaneEvent, Workspace};
mod settings;
mod theme;
use settings::Settings;
use tabs::Tab;
mod preview;
mod view;
struct Browser {
    git_badges: std::collections::HashMap<PathBuf, &'static str>,
    split: bool,
    media: preview::Cache,
    focus: FocusHandle,
    theme: theme::Theme,
    places: Vec<(&'static str, PathBuf)>,
    drives: Vec<drives::Drive>,
    drive_scan: Option<Task<()>>,
    tree: view::Tree,
    tabs: Vec<Tab>,
    active: usize,
    next_id: usize,
    closed: Vec<PathBuf>,
}

impl Browser {
    fn new(path: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        if cx.try_global::<Library>().is_none() {
            cx.set_global(Library::load());
        }
        cx.observe_global::<Library>(|_, cx| cx.notify()).detach();
        if cx.try_global::<Settings>().is_none() {
            cx.set_global(Settings::default());
        }
        cx.observe_global::<Settings>(|b, cx| {
            b.theme = cx.global::<Settings>().theme;
            cx.notify()
        })
        .detach();
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let places: Vec<_> = [
            ("Home", dirs::home_dir()),
            ("Desktop", dirs::desktop_dir()),
            ("Documents", dirs::document_dir()),
            ("Downloads", dirs::download_dir()),
            ("Pictures", dirs::picture_dir()),
            ("Music", dirs::audio_dir()),
            ("Videos", dirs::video_dir()),
        ]
        .into_iter()
        .filter_map(|(n, p)| Some((n, p?)))
        .collect();
        let mut app = Self {
            git_badges: Default::default(),
            split: false,
            media: Default::default(),
            focus,
            theme: cx.global::<Settings>().theme,
            places,
            drives: Vec::new(),
            drive_scan: None,
            tree: Default::default(),
            tabs: vec![Tab::new(0, path, cx)],
            active: 0,
            next_id: 1,
            closed: vec![],
        };
        app.refresh(cx);
        app
    }
    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.load(cx);
        self.refresh_tree(cx);
        self.scan_drives(cx);
    }
    fn scan_drives(&mut self, cx: &mut Context<Self>) {
        let scan = cx.background_spawn(async { drives::list() });
        self.drive_scan = Some(cx.spawn(async move |this, cx| {
            let drives = scan.await;
            let _ = this.update(cx, |browser, cx| {
                browser.drives = drives;
                browser.drive_scan = None;
                cx.notify();
            });
        }));
    }
    fn visit(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.current_mut().history.visit(path);
        self.current_mut().reset_query();
        self.load(cx);
    }
    fn step(&mut self, n: isize, cx: &mut Context<Self>) {
        if self.current_mut().history.step(n) {
            self.current_mut().reset_query();
            self.load(cx);
        }
    }
    fn up(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = display_path(self.current().history.current(), cx).parent() {
            self.visit(p.to_owned(), cx)
        }
    }
    fn load(&mut self, cx: &mut Context<Self>) {
        self.load_at(self.active, cx);
    }
    fn load_at(&mut self, index: usize, cx: &mut Context<Self>) {
        let tab = &mut self.tabs[index];
        let path = tab.history.current().to_owned();
        tab.generation += 1;
        let key = (tab.id, tab.generation);
        tab.error = None;
        tab.busy = true;
        tab.visible.clear();
        tab.listing = Listing::default();
        tab.clear_selection();
        cx.notify();
        tab.search_task = None;
        tab.scroll = UniformListScrollHandle::new();
        if tab.recursive {
            if tab.query.trim().is_empty() {
                tab.busy = false;
                return;
            }
            let query = match Query::parse(&tab.query) {
                Ok(q) => q,
                Err(message) => {
                    tab.error = Some(message.to_owned());
                    tab.busy = false;
                    return;
                }
            };
            let hidden = tab.hidden;
            // Dropping the tab task closes the receiver and cancels an obsolete walk.
            tab.search_task = Some(cx.spawn(async move |this, cx| {
                #[cfg(not(test))]
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(150))
                    .await;
                let (tx, rx) = async_channel::unbounded();
                let scan = cx.background_executor().spawn(async move {
                    query.scan(
                        &path,
                        hidden,
                        || tx.is_closed(),
                        |batch| {
                            let _ = tx.try_send(batch);
                        },
                    )
                });
                while let Ok(batch) = rx.recv().await {
                    if !this
                        .update(cx, |s, cx| {
                            let Some(tab) = s.request_tab(key) else {
                                return false;
                            };
                            let start = tab.listing.entries.len();
                            tab.listing.entries.extend(batch);
                            tab.visible.extend(start..tab.listing.entries.len());
                            cx.notify();
                            true
                        })
                        .unwrap_or(false)
                    {
                        return;
                    }
                }
                let totals = scan.await;
                let _ = this.update(cx, |s, cx| {
                    if let Some(tab) = s.request_tab(key) {
                        tab.listing.skipped = totals.skipped;
                        tab.busy = false;
                        tab.resort();
                        cx.notify();
                    }
                });
            }));
            return;
        }
        let scan = cx.background_spawn(async move { Listing::read(&path) });
        cx.spawn(async move |this, cx| {
            let result = scan.await;
            let _ = this.update(cx, |s, cx| {
                let Some(tab) = s.request_tab(key) else {
                    return;
                };
                tab.busy = false;
                tab.listing = result.unwrap_or_else(|e| {
                    tab.error = Some(e.to_string());
                    Listing::default()
                });
                tab.refilter();
                cx.notify();
            });
        })
        .detach();
    }
    fn toggle_search(&mut self, cx: &mut Context<Self>) {
        if self.current().recursive {
            self.current_mut().reset_query();
        } else {
            self.current_mut().recursive = true;
        }
        self.load(cx);
    }
    fn filter(&mut self, cx: &mut Context<Self>) {
        if self.current().recursive {
            self.load(cx);
            return;
        }
        self.current_mut().refilter();
        cx.notify();
    }
    fn choose(&mut self, cx: &mut Context<Self>) {
        let id = self.current().id;
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open folder".into()),
        });
        cx.spawn(async move |this, cx| {
            let result = picker.await;
            let _ = this.update(cx, |s, cx| {
                let Some(index) = s.tabs.iter().position(|t| t.id == id) else {
                    return;
                };
                match result {
                    Ok(Ok(Some(paths))) => {
                        if let Some(path) = paths.into_iter().next() {
                            s.tabs[index].history.visit(path);
                            s.tabs[index].query.clear();
                            s.load_at(index, cx)
                        }
                    }
                    Ok(Err(e)) => {
                        s.tabs[index].error = Some(e.to_string());
                        cx.notify()
                    }
                    _ => (),
                }
            });
        })
        .detach();
    }
    fn open(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(&index) = self.current().visible.get(i) else {
            return;
        };
        let item = &self.current().listing.entries[index];
        let path = item.path.clone();
        if item.folder {
            self.visit(path, cx);
            return;
        }
        if archive_source(&path, cx).is_some() {
            self.current_mut().preview = true;
            cx.notify();
        } else if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("fpvault"))
        {
            cx.emit(PaneEvent::Vault(path));
        } else if archive::Format::detect(&path).is_some() {
            cx.emit(PaneEvent::Archive(path));
        } else {
            self.launch_file(path, cx);
        }
    }
    fn launch_file(&self, path: PathBuf, cx: &mut Context<Self>) {
        self.launch_with(path, |p| open::that(p), cx)
    }
    fn launch_with(
        &self,
        path: PathBuf,
        launch: impl FnOnce(&std::path::Path) -> std::io::Result<()> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let key = (self.current().id, self.current().generation);
        let task = cx.background_spawn(async move {
            if !path.is_file() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "File is missing or inaccessible.",
                ));
            }
            launch(&path).map(|_| path)
        });
        cx.spawn(async move |this, cx| match task.await {
            Ok(path) => {
                cx.update(|cx| Library::record(path, cx));
            }
            Err(e) => {
                let _ = this.update(cx, |s, cx| {
                    if let Some(tab) = s.request_tab(key) {
                        tab.error = Some(e.to_string());
                        cx.notify()
                    }
                });
            }
        })
        .detach();
    }
    fn toggle_grid(&mut self, cx: &mut Context<Self>) {
        let tab = self.current_mut();
        tab.grid = !tab.grid;
        tab.scroll = UniformListScrollHandle::new();
        tab.columns = 0;
        cx.notify()
    }
    fn toggle_preview(&mut self, cx: &mut Context<Self>) {
        self.current_mut().preview = !self.current().preview;
        cx.notify()
    }
    fn keys(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let k = &event.keystroke;
        if k.modifiers.alt {
            match k.key.as_str() {
                "enter" if k.modifiers.shift => {
                    let tab = self.current();
                    if let Some(i) = tab.selected.and_then(|i| tab.visible.get(i))
                        && let entry = &tab.listing.entries[*i]
                        && entry.folder
                    {
                        cx.emit(PaneEvent::OpenOther(entry.path.clone()));
                    }
                }
                "p" => self.toggle_preview(cx),
                "left" => self.step(-1, cx),
                "right" => self.step(1, cx),
                "up" => self.up(cx),
                _ => (),
            }
            return;
        }
        if k.modifiers.control || k.modifiers.platform {
            match k.key.as_str() {
                "a" => {
                    self.current_mut().select_all();
                    cx.notify();
                }
                "t" if k.modifiers.shift => {
                    if let Some(path) = self.closed.pop() {
                        self.new_tab(path, cx)
                    }
                }
                "t" => self.new_tab(self.current().history.current().to_owned(), cx),
                "w" => self.close_tab(self.active, cx),
                "tab" => self.cycle_tab(k.modifiers.shift, cx),
                "enter" => {
                    if let Some(i) = self.current().selected {
                        self.open_folder_tab(i, cx)
                    }
                }
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" => {
                    let digit = k.key.as_bytes()[0] - b'0';
                    self.activate_tab(
                        if digit == 9 {
                            self.tabs.len() - 1
                        } else {
                            digit as usize - 1
                        },
                        cx,
                    );
                }
                "l" if k.modifiers.shift => self.toggle_theme(cx),
                "f" => self.toggle_search(cx),
                "d" if !event.is_held && k.modifiers.shift => self.toggle_favorites(cx),
                "d" if !event.is_held => self.toggle_bookmark(cx),
                "g" => self.toggle_grid(cx),
                "o" => self.choose(cx),
                "r" => self.load(cx),
                "h" => {
                    self.current_mut().hidden = !self.current().hidden;
                    self.filter(cx)
                }
                _ => (),
            }
            return;
        }
        match k.key.as_str() {
            "f6" if k.modifiers.shift => cx.emit(PaneEvent::Quad),
            "f6" => cx.emit(PaneEvent::Toggle),
            "tab" if self.split && k.modifiers.shift => cx.emit(PaneEvent::Previous),
            "tab" if self.split => cx.emit(PaneEvent::Switch),
            "f5" => self.refresh(cx),
            "enter" => {
                if let Some(i) = self
                    .current()
                    .selected
                    .or_else(|| (!self.current().query.is_empty()).then_some(0))
                {
                    self.open(i, cx)
                }
            }
            "backspace" if self.current().query.is_empty() => self.up(cx),
            "backspace" => {
                self.current_mut().query.pop();
                self.filter(cx)
            }
            "escape" if self.current().recursive => self.toggle_search(cx),
            "escape" => {
                self.current_mut().reset_query();
                self.filter(cx)
            }
            "up" | "down" | "left" | "right"
                if !self.current().visible.is_empty()
                    && (self.current().grid || matches!(k.key.as_str(), "up" | "down")) =>
            {
                let columns = self.current().columns.max(1);
                let stride = if matches!(k.key.as_str(), "left" | "right") {
                    1
                } else {
                    columns
                };
                let i = self.current().selected.map_or(0, |i| {
                    if matches!(k.key.as_str(), "left" | "up") {
                        i.saturating_sub(stride)
                    } else {
                        (i + stride).min(self.current().visible.len() - 1)
                    }
                });
                self.current_mut().select(i, false, k.modifiers.shift);
                self.current()
                    .scroll
                    .scroll_to_item(i / columns, ScrollStrategy::Nearest);
                cx.notify();
            }
            _ => {
                if let Some(text) = k
                    .key_char
                    .as_ref()
                    .filter(|t| !t.chars().any(char::is_control))
                {
                    self.current_mut().query.push_str(text);
                    self.filter(cx)
                }
            }
        }
    }
}

fn app_icon() -> image::RgbaImage {
    image::load_from_memory(include_bytes!("../assets/filepika.png"))
        .expect("bundled FilePika icon")
        .into_rgba8()
}

fn main() {
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--check-vision")) {
        if let Err(e) = gallery::detect::Detectors::load()
            .and_then(|m| m.detect(&image::DynamicImage::new_rgb8(64, 64)))
        {
            eprintln!("Bundled vision inference failed: {e}");
            std::process::exit(1);
        }
        return;
    }
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--check-llm")) {
        #[cfg(bundled_llm)]
        if let Ok(text) = llm::generate(
            "What is the capital of France?",
            &[],
            &Default::default(),
            |_| {},
        ) && !text.trim().is_empty()
        {
            return;
        }
        eprintln!("Bundled inference failed");
        std::process::exit(1);
    }
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--check-ocr")) {
        if crate::content::check_bundle() {
            return;
        }
        eprintln!("Bundled OCR failed");
        std::process::exit(1);
    }
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--check-smartctl")) {
        #[cfg(bundled_smartctl)]
        if storage::health::check_bundle() {
            return;
        }
        eprintln!("Bundled smartctl 7.5 unavailable");
        std::process::exit(1);
    }
    #[cfg(bundled_git)]
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--check-git")) {
        if let Err(error) = git::check() {
            eprintln!("{error}");
            std::process::exit(1);
        }
        return;
    }
    #[cfg(bundled_rclone)]
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--check-rclone")) {
        if let Err(error) = rclone::check() {
            eprintln!("Bundled rclone failed: {error}");
            std::process::exit(1);
        }
        return;
    }
    #[cfg(bundled_media)]
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--check-media-tools")) {
        let tools = media_tools::Tools::new().expect("extract media tools");
        for name in ["ffmpeg", "ffprobe"] {
            assert!(
                std::process::Command::new(tools.path(name).unwrap())
                    .arg("-version")
                    .status()
                    .unwrap()
                    .success()
            );
        }
        return;
    }
    #[cfg(windows)]
    let start_at_sign_in = windows_shell::installer_action();
    #[cfg(not(windows))]
    let start_at_sign_in = false;
    let prefs = Settings::load();
    let explicit = (!start_at_sign_in)
        .then(|| std::env::args_os().nth(1))
        .flatten()
        .map(PathBuf::from);
    let normal_launch = explicit.is_none();
    let path = explicit
        .or_else(|| prefs.start_path())
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."));
    let path = std::path::absolute(&path).unwrap_or(path);
    gpui_platform::application().run(move |cx| {
        cx.set_global(prefs);
        let bounds = Bounds::centered(None, size(px(1040.), px(680.)), cx);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit()
            }
        })
        .detach();
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                #[cfg(target_os = "linux")]
                icon: Some(std::sync::Arc::new(app_icon())),
                #[cfg(target_os = "linux")]
                app_id: Some("space.filepika.FilePika".into()),
                window_min_size: Some(size(px(720.), px(460.))),
                ..Default::default()
            },
            move |window, cx| {
                window.set_window_title("FilePika");
                cx.new(|cx| {
                    let mut workspace = Workspace::new(path, window, cx);
                    if normal_launch {
                        workspace.setup_session(window, cx);
                    }
                    workspace
                })
            },
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
