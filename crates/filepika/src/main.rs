#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
use filepika_core::{History, Listing};
use gpui::{prelude::*, *};
use std::{ops::Range, path::PathBuf};

mod theme;
mod view;
struct Browser {
    focus: FocusHandle,
    theme: theme::Theme,
    history: History,
    listing: Listing,
    visible: Vec<usize>,
    selected: Option<usize>,
    scroll: UniformListScrollHandle,
    places: Vec<(&'static str, PathBuf)>,
    query: String,
    hidden: bool,
    busy: bool,
    error: Option<String>,
    generation: u64,
}

impl Browser {
    fn new(path: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let mut places: Vec<_> = [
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
        if let Some(root) = path.ancestors().last() {
            places.push(("Root", root.to_owned()));
        }
        let mut app = Self {
            focus,
            theme: theme::Theme::load(),
            history: History::new(path),
            listing: Listing::default(),
            visible: vec![],
            selected: None,
            scroll: UniformListScrollHandle::new(),
            places,
            query: String::new(),
            hidden: false,
            busy: false,
            error: None,
            generation: 0,
        };
        app.load(cx);
        app
    }
    fn visit(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.history.visit(path);
        self.query.clear();
        self.load(cx);
    }
    fn step(&mut self, n: isize, cx: &mut Context<Self>) {
        if self.history.step(n) {
            self.query.clear();
            self.load(cx);
        }
    }
    fn up(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = self.history.current().parent() {
            self.visit(p.to_owned(), cx)
        }
    }
    fn load(&mut self, cx: &mut Context<Self>) {
        let path = self.history.current().to_owned();
        self.generation += 1;
        let generation = self.generation;
        self.error = None;
        self.busy = true;
        self.visible.clear();
        self.listing = Listing::default();
        if let Some((_, root)) = self.places.last_mut().filter(|(name, _)| *name == "Root")
            && let Some(current_root) = path.ancestors().last()
        {
            *root = current_root.to_owned();
        }
        self.selected = None;
        cx.notify();
        let scan = cx.background_spawn(async move { Listing::read(&path) });
        cx.spawn(async move |this, cx| {
            let result = scan.await;
            let _ = this.update(cx, |s, cx| {
                // Older directory scans can finish after a newer navigation.
                if s.generation != generation {
                    return;
                }
                s.busy = false;
                s.listing = result.unwrap_or_else(|e| {
                    s.error = Some(e.to_string());
                    Listing::default()
                });
                s.filter(cx);
            });
        })
        .detach();
    }
    fn filter(&mut self, cx: &mut Context<Self>) {
        if !self.busy {
            self.visible = self.listing.visible(&self.query, self.hidden);
        }
        self.selected = None;
        self.scroll = UniformListScrollHandle::new();
        cx.notify();
    }
    fn choose(&mut self, cx: &mut Context<Self>) {
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open folder".into()),
        });
        cx.spawn(async move |this, cx| {
            let result = picker.await;
            let _ = this.update(cx, |s, cx| match result {
                Ok(Ok(Some(paths))) => {
                    if let Some(path) = paths.into_iter().next() {
                        s.visit(path, cx)
                    }
                }
                Ok(Err(e)) => {
                    s.error = Some(e.to_string());
                    cx.notify()
                }
                _ => (),
            });
        })
        .detach();
    }
    fn open(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(&index) = self.visible.get(i) else {
            return;
        };
        let item = &self.listing.entries[index];
        let path = item.path.clone();
        if item.folder {
            self.visit(path, cx);
            return;
        }
        let generation = self.generation;
        let task = cx.background_spawn(async move { open::that(path) });
        cx.spawn(async move |this, cx| {
            if let Err(e) = task.await {
                let _ = this.update(cx, |s, cx| {
                    if s.generation == generation {
                        s.error = Some(e.to_string());
                        cx.notify()
                    }
                });
            }
        })
        .detach();
    }
    fn keys(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let k = &event.keystroke;
        if k.modifiers.alt {
            match k.key.as_str() {
                "left" => self.step(-1, cx),
                "right" => self.step(1, cx),
                "up" => self.up(cx),
                _ => (),
            }
            return;
        }
        if k.modifiers.control || k.modifiers.platform {
            match k.key.as_str() {
                "l" if k.modifiers.shift => self.toggle_theme(cx),
                "o" => self.choose(cx),
                "r" => self.load(cx),
                "h" => {
                    self.hidden = !self.hidden;
                    self.filter(cx)
                }
                _ => (),
            }
            return;
        }
        match k.key.as_str() {
            "f5" => self.load(cx),
            "enter" => {
                if let Some(i) = self
                    .selected
                    .or_else(|| (!self.query.is_empty()).then_some(0))
                {
                    self.open(i, cx)
                }
            }
            "backspace" if self.query.is_empty() => self.up(cx),
            "backspace" => {
                self.query.pop();
                self.filter(cx)
            }
            "escape" => {
                self.query.clear();
                self.filter(cx)
            }
            "up" | "down" if !self.visible.is_empty() => {
                let i = self.selected.map_or(0, |i| {
                    if k.key == "up" {
                        i.saturating_sub(1)
                    } else {
                        (i + 1).min(self.visible.len() - 1)
                    }
                });
                self.selected = Some(i);
                self.scroll.scroll_to_item(i, ScrollStrategy::Nearest);
                cx.notify();
            }
            _ => {
                if let Some(text) = k
                    .key_char
                    .as_ref()
                    .filter(|t| !t.chars().any(char::is_control))
                {
                    self.query.push_str(text);
                    self.filter(cx)
                }
            }
        }
    }
}

fn main() {
    let path = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."));
    let path = std::path::absolute(&path).unwrap_or(path);
    gpui_platform::application().run(move |cx| {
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
                window_min_size: Some(size(px(720.), px(460.))),
                ..Default::default()
            },
            move |window, cx| {
                window.set_window_title("FilePika");
                cx.new(|cx| Browser::new(path, window, cx))
            },
        )
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
