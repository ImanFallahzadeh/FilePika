use super::*;
mod activity;
mod analysis;
mod assistant;
mod restore;
mod rules;
use filepika_core::operations::analysis::Mode;
mod archives;
mod bulk;
mod cleanup;
mod compare;
mod conflict;
mod console;
mod developer;
mod diff;
mod encryption;
mod gallery;
mod instant;
mod network;
mod organize;
mod palette;
mod parts;
mod plugins;
mod properties;
mod queue;
mod quick;
mod sharing;
mod shelf;
mod storage_center;
mod studio;
mod terminal;
mod vault;
use filepika_core::operations::{Control, Operation, Step, Transfer};
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq)]
enum Direction {
    Forward,
    Undo,
    Redo,
}
struct Active {
    control: Arc<Control>,
    total: usize,
}
type Batch = Vec<Step>;

use theme::Palette;

#[derive(Default)]
pub(super) struct Operations {
    git_tool: crate::git::Tool,
    developer: Option<developer::Panel>,
    studio: Option<studio::Panel>,
    share: Option<sharing::Panel>,
    trusted_inbox: Option<(crate::share::Peer, String, std::time::Instant)>,
    quick: Option<quick::Look>,
    gallery: Option<gallery::Panel>,
    assistant: Option<assistant::Panel>,
    encryption: Option<encryption::Dialog>,
    vault: Option<vault::Panel>,
    #[cfg(any(windows, target_os = "macos"))]
    quick_unlock: Option<vault::biometrics::QuickUnlock>,
    plugins: Option<plugins::Dialog>,
    activity: Option<Prompt>,
    recovery: Option<restore::Panel>,
    storage: Option<storage_center::Panel>,
    cleanup: Option<cleanup::Panel>,
    rules: Option<rules::Panel>,
    watches: Vec<rules::ActiveRule>,
    instant: instant::Search,
    organize: Option<organize::Dialog>,
    clipboard: Option<native::Files>,
    system: native::Bridge,
    network: Option<network::Panel>,
    rclone: crate::rclone::Tool,
    menu: Option<Point<Pixels>>,
    palette: Option<palette::Picker>,
    archive: Option<archives::Dialog>,
    bulk: Option<bulk::Dialog>,
    comparison: Option<compare::Dialog>,
    diff: Option<diff::Viewer>,
    console: Option<console::Session>,
    analysis: Option<analysis::Dialog>,
    prompt: Option<Prompt>,
    properties: Option<properties::Properties>,
    parts: Option<parts::Dialog>,
    shelf: shelf::State,
    running: Option<Active>,
    queue: queue::Queue,
    conflict: Option<conflict::Dialog>,
    undo: Vec<Batch>,
    redo: Vec<Batch>,
    status: String,
    failed: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Command {
    New,
    Copy,
    Cut,
    Paste,
    Tags,
    Rename,
    Trash,
}
impl Command {
    fn label(self) -> &'static str {
        match self {
            Self::New => "New folder",
            Self::Copy => "Copy",
            Self::Cut => "Cut",
            Self::Paste => "Paste",
            Self::Tags => "Tags & colors",
            Self::Rename => "Rename",
            Self::Trash => "Trash",
        }
    }
}

pub(super) fn field(text: String) -> Prompt {
    Prompt {
        command: Command::New,
        path: PathBuf::new(),
        trash_paths: vec![],
        selection: 0..text.len(),
        text,
    }
}

pub(super) struct Prompt {
    trash_paths: Vec<PathBuf>,
    command: Command,
    path: PathBuf,
    pub(super) text: String,
    // Byte offsets always lie on UTF-8 boundaries.
    selection: std::ops::Range<usize>,
}
impl Prompt {
    pub(super) fn input(&self, t: Palette) -> Div {
        let p = self;
        let range = p.selection.clone();
        div()
            .flex()
            .items_center()
            .h(px(40.))
            .rounded_md()
            .px_2()
            .bg(rgb(t.surface))
            .border_1()
            .border_color(rgb(t.accent))
            .overflow_hidden()
            .child(
                div()
                    .flex_shrink_0()
                    .child(p.text[..range.start].to_owned()),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .bg(rgb(t.accent))
                    .text_color(rgb(t.canvas))
                    .when(range.is_empty(), |el| el.w(px(2.)).h(px(20.)))
                    .child(p.text[range.clone()].to_owned()),
            )
            .child(div().flex_shrink_0().child(p.text[range.end..].to_owned()))
    }
    fn replace(&mut self, value: &str) {
        let end = self.selection.start + value.len();
        self.text.replace_range(self.selection.clone(), value);
        self.selection = end..end;
    }
    pub(super) fn edit(&mut self, k: &Keystroke, cx: &App) {
        if k.modifiers.control || k.modifiers.platform {
            match k.key.as_str() {
                "a" => self.selection = 0..self.text.len(),
                "v" => {
                    if let Some(value) = cx.read_from_clipboard().and_then(|item| item.text()) {
                        self.replace(value.trim_end_matches(['\r', '\n']));
                    }
                }
                _ => (),
            }
            return;
        }
        let start = self.selection.start;
        let end = self.selection.end;
        let before = self.text[..start]
            .char_indices()
            .next_back()
            .map_or(0, |(i, _)| i);
        let after = self.text[end..]
            .chars()
            .next()
            .map_or(end, |c| end + c.len_utf8());
        let caret = match k.key.as_str() {
            "home" => 0,
            "end" => self.text.len(),
            "left" => {
                if start == end {
                    before
                } else {
                    start
                }
            }
            "right" => {
                if start == end {
                    after
                } else {
                    end
                }
            }
            "backspace" | "delete" => {
                if start == end {
                    self.selection = if k.key == "backspace" {
                        before..end
                    } else {
                        start..after
                    };
                }
                self.replace("");
                return;
            }
            _ => {
                if let Some(text) = &k.key_char
                    && !text.chars().any(char::is_control)
                {
                    self.replace(text)
                }
                return;
            }
        };
        self.selection = caret..caret;
    }
}
impl Workspace {
    pub(super) fn operation_keys(
        &mut self,
        e: &KeyDownEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let k = &e.keystroke;
        #[cfg(all(target_os = "linux", not(test)))]
        if k.key == "escape" {
            native::cancel();
        }
        if self.ops.parts.is_some() {
            self.parts_key(e, cx);
            return;
        }
        if self.ops.vault.is_some() {
            self.vault_key(e, cx);
            return;
        }
        if self.ops.conflict.is_some() {
            self.conflict_keys(e, cx);
            return;
        }
        if self.ops.assistant.is_some() {
            self.assistant_key(e, cx);
            return;
        }
        if self.ops.cleanup.is_some() {
            cx.stop_propagation();
            if k.key == "escape" && !e.is_held {
                self.close_cleanup(cx);
            }
            return;
        }
        if self.ops.storage.is_some() {
            cx.stop_propagation();
            if k.key == "escape" && !e.is_held {
                self.close_storage(cx);
            }
            return;
        }
        if self.ops.recovery.is_some() && self.ops.diff.is_none() {
            cx.stop_propagation();
            if k.key == "escape" && !e.is_held {
                self.close_recovery(cx);
            }
            return;
        }
        if self.ops.studio.is_some() {
            self.studio_key(e, cx);
            return;
        }
        if self.ops.share.is_some() {
            self.share_key(e, cx);
            return;
        }
        if self.ops.developer.is_some() {
            self.developer_key(e, cx);
            return;
        }
        if self.layouts.is_some() {
            self.layout_keys(e, cx);
            return;
        }
        if self.ops.quick.is_some() {
            self.quick_key(e, cx);
            return;
        }
        if self.ops.gallery.is_some() {
            self.gallery_key(e, cx);
            return;
        }
        if self.ops.encryption.is_some() {
            self.encryption_key(e, cx);
            return;
        }
        if self.ops.plugins.is_some() {
            cx.stop_propagation();
            if k.key == "escape" {
                self.ops.plugins = None;
                cx.notify();
            }
            return;
        }
        if self.ops.activity.is_some() || self.ops.rules.is_some() {
            cx.stop_propagation();
            if let Some(filter) = &mut self.ops.activity {
                if k.key == "escape" {
                    self.ops.activity = None;
                } else {
                    filter.edit(k, cx);
                }
            } else {
                self.rule_key(k, cx);
            }
            cx.notify();
            return;
        }
        if self.ops.organize.is_some() {
            self.organize_key(e, cx);
            return;
        }
        if self.ops.instant.visible {
            self.instant_key(e, cx);
            return;
        }
        if self.dashboard {
            cx.stop_propagation();
            match k.key.as_str() {
                "escape" | "backspace" => {
                    self.dashboard = false;
                    cx.notify();
                }
                "f5" => self.panes[self.active].update(cx, |b, cx| b.scan_drives(cx)),
                _ => {}
            }
            return;
        }
        if self.ops.queue.open {
            cx.stop_propagation();
            if matches!(k.key.as_str(), "escape" | "f10") && !e.is_held {
                self.ops.queue.open = false;
                cx.notify();
            }
            return;
        }
        if self.console_visible() {
            cx.stop_propagation();
            self.console_key(e, cx);
            return;
        }
        if self.ops.analysis.is_some() {
            cx.stop_propagation();
            match k.key.as_str() {
                "escape" => self.close_analysis(cx),
                "backspace" => self.analysis_up(cx),
                _ => (),
            }
            return;
        }
        if self.ops.diff.is_some() {
            cx.stop_propagation();
            self.diff_action(&k.key, cx);
            return;
        }
        if self.ops.comparison.is_some() {
            cx.stop_propagation();
            if k.key == "escape" {
                self.close_comparison(cx);
            }
            return;
        }
        if self.ops.network.is_some() {
            self.network_key(e, cx);
            return;
        }
        if self.ops.palette.is_some() {
            self.palette_key(e, cx);
            return;
        }
        if self.preferences.is_some() {
            cx.stop_propagation();
            if k.key == "escape" || k.key == "enter" {
                self.preferences = None;
                cx.notify();
            }
            return;
        }
        if self.ops.menu.take().is_some() {
            cx.notify();
            if k.key == "escape" {
                cx.stop_propagation();
                return;
            }
        }
        if self.ops.archive.is_some() {
            self.archive_keys(e, cx);
            return;
        }
        if self.ops.bulk.is_some() {
            self.bulk_key(k, cx);
            return;
        }
        if let Some(prompt) = &mut self.ops.prompt {
            cx.stop_propagation();
            match k.key.as_str() {
                "escape" => self.ops.prompt = None,
                "enter" if !e.is_held => self.confirm(cx),
                _ if prompt.command != Command::Trash => prompt.edit(k, cx),
                _ => (),
            }
            cx.notify();
            return;
        }
        if self.ops.properties.is_some() {
            cx.stop_propagation();
            if matches!(k.key.as_str(), "escape" | "enter") && !e.is_held {
                self.ops.properties = None;
                cx.notify();
            }
            return;
        }
        if self.shelf_key(e, cx) {
            return;
        }
        if (k.modifiers.control || k.modifiers.platform) && !k.modifiers.alt {
            if k.modifiers.shift && k.key == "space" {
                cx.stop_propagation();
                if !e.is_held {
                    if self.ops.shelf.visible {
                        self.ops.shelf.visible = false;
                        cx.notify()
                    } else {
                        self.show_shelf(false, cx)
                    }
                }
                return;
            }
            if k.modifiers.shift && k.key == "u" {
                cx.stop_propagation();
                if !e.is_held {
                    self.open_vault(cx)
                }
                return;
            }
            if k.modifiers.shift && k.key == "i" {
                cx.stop_propagation();
                if !e.is_held {
                    self.open_assistant(cx)
                }
                return;
            }
            if k.modifiers.shift && k.key == "m" {
                cx.stop_propagation();
                if !e.is_held {
                    self.open_studio(cx);
                }
                return;
            }
            if k.modifiers.shift && k.key == "s" {
                cx.stop_propagation();
                if !e.is_held {
                    self.open_share(None, cx);
                }
                return;
            }
            if k.modifiers.shift && k.key == "b" {
                cx.stop_propagation();
                if !e.is_held {
                    self.open_developer(cx);
                }
                return;
            }
            if k.modifiers.shift && k.key == "f" {
                cx.stop_propagation();
                if !e.is_held {
                    self.open_instant(cx);
                }
                return;
            }
            if k.key == "k" {
                cx.stop_propagation();
                if !e.is_held {
                    if k.modifiers.shift {
                        self.open_cloud(cx);
                    } else {
                        self.open_network(cx);
                    }
                }
                return;
            }
            let picker = k.modifiers.shift && k.key == "p";
            if k.key == "j" && !k.modifiers.shift {
                cx.stop_propagation();
                if !e.is_held {
                    self.show_console(cx);
                }
                return;
            }
            let terminal =
                !k.modifiers.shift && matches!(k.key.as_str(), "`" | "backquote" | "grave");
            if picker || terminal {
                cx.stop_propagation();
                if !e.is_held && self.ops.running.is_none() {
                    if picker {
                        self.open_palette(cx)
                    } else {
                        self.open_terminal(false, cx)
                    }
                }
                return;
            }
        }
        if (k.modifiers.control || k.modifiers.platform) && matches!(k.key.as_str(), "," | "comma")
        {
            cx.stop_propagation();
            if !e.is_held && self.ops.running.is_none() {
                self.open_preferences(cx);
            }
            return;
        }
        if k.modifiers.alt && k.key == "enter" && !k.modifiers.shift {
            cx.stop_propagation();
            if !e.is_held {
                self.show_properties(cx);
            }
            return;
        }
        if k.modifiers.alt {
            return;
        }
        let primary = k.modifiers.control || k.modifiers.platform;
        if !primary && !k.modifiers.shift && k.key == "space" {
            let tab = self.panes[self.active].read(cx).current();
            if !tab.recursive && tab.query.is_empty() && tab.selected.is_some() {
                cx.stop_propagation();
                if !e.is_held {
                    self.quick_open(cx);
                }
                return;
            }
        }
        if !primary && k.key == "f3" {
            cx.stop_propagation();
            if !e.is_held {
                self.open_gallery(cx);
            }
            return;
        }
        if !primary && k.key == "f11" {
            cx.stop_propagation();
            if !e.is_held {
                self.open_recovery(false, cx);
            }
            return;
        }
        if !primary && k.key == "f12" {
            cx.stop_propagation();
            if !e.is_held {
                self.open_layouts(cx);
            }
            return;
        }
        if !primary && k.key == "f10" {
            cx.stop_propagation();
            if !e.is_held {
                self.open_queue(cx);
            }
            return;
        }
        if !primary && k.modifiers.shift && k.key == "f8" {
            cx.stop_propagation();
            if !e.is_held {
                self.open_cleanup(cx);
            }
            return;
        }
        if !primary && k.modifiers.shift && k.key == "f9" {
            cx.stop_propagation();
            if !e.is_held {
                self.open_storage(cx);
            }
            return;
        }
        if !primary && matches!(k.key.as_str(), "f8" | "f9") {
            cx.stop_propagation();
            if !e.is_held {
                self.analyze(
                    if k.key == "f8" {
                        Mode::Duplicates
                    } else {
                        Mode::Usage
                    },
                    cx,
                );
            }
            return;
        }
        if !primary && k.key == "f7" && k.modifiers.shift {
            cx.stop_propagation();
            if !e.is_held {
                self.compare_selected(cx);
            }
            return;
        }
        if !primary && k.key == "f7" && self.split {
            cx.stop_propagation();
            if !e.is_held {
                self.compare_folders(cx);
            }
            return;
        }
        if k.key == "escape"
            && let Some(active) = &self.ops.running
        {
            active.control.cancel();
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if primary && matches!(k.key.as_str(), "z" | "y") {
            cx.stop_propagation();
            if !e.is_held {
                self.history(k.key == "y" || k.modifiers.shift, cx);
            }
            return;
        }
        let cmd = match (primary, k.key.as_str()) {
            (true, "c") => Command::Copy,
            (true, "x") => Command::Cut,
            (true, "v") if self.panes[self.active].read(cx).current().recursive => {
                cx.stop_propagation();
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    self.panes[self.active].update(cx, |b, cx| {
                        b.current_mut()
                            .query
                            .extend(text.chars().filter(|c| !c.is_control()).take(1024));
                        b.filter(cx);
                    });
                }
                return;
            }
            (true, "v") => Command::Paste,
            (true, "n") if k.modifiers.shift => Command::New,
            (false, "delete") => Command::Trash,
            (true, "g") if k.modifiers.shift => Command::Tags,
            (false, "f2") => Command::Rename,
            (false, "escape")
                if self.ops.clipboard.is_some()
                    && !self.panes[self.active].read(cx).current().recursive
                    && self.panes[self.active].read(cx).current().query.is_empty() =>
            {
                let old = self.ops.clipboard.take();
                self.ops.status.clear();
                if let Err(e) = self.ops.system.reconcile(&old, &None) {
                    self.ops.status = format!("Clipboard: {e}");
                }
                cx.notify();
                return;
            }
            _ => return,
        };
        cx.stop_propagation();
        if !e.is_held {
            self.command(cmd, cx)
        }
    }

    fn command(&mut self, cmd: Command, cx: &mut Context<Self>) {
        if self.ops.prompt.is_some()
            || (self.ops.running.is_some()
                && (!self.ops.queue.active()
                    || !matches!(cmd, Command::Copy | Command::Cut | Command::Paste)))
        {
            return;
        }
        self.ops.failed = false;
        self.ops.status.clear();
        cx.notify();
        let tab = self.panes[self.active].read(cx).current();
        let parent = tab.history.current().to_owned();
        if cmd != Command::Copy
            && (archive_source(&parent, cx).is_some()
                || tab
                    .selected_paths()
                    .iter()
                    .any(|p| archive_source(p, cx).is_some()))
        {
            self.ops.status = "Read-only archive".into();
            return;
        }
        if cmd == Command::Paste {
            match self.ops.system.paste(&self.ops.clipboard) {
                Ok(Some((sources, mode))) => {
                    self.ops.shelf.remember(&(sources.clone(), mode), cx);
                    self.ops.clipboard = Some((sources.clone(), mode));
                    self.transfer(sources, parent, mode, true, cx);
                }
                Ok(None) => {
                    self.ops.clipboard = None;
                    self.ops.status = "No files on the clipboard".into();
                }
                Err(e) => {
                    self.ops.failed = true;
                    self.ops.status = format!("Clipboard unavailable: {e}");
                }
            }
            return;
        }
        if cmd == Command::New {
            self.ops.prompt = Some(Prompt {
                trash_paths: vec![],
                command: cmd,
                path: parent,
                text: "New folder".into(),
                selection: 0..10,
            });
            return;
        }
        // Tag every marked entry, including children of selected folders.
        let paths = if cmd == Command::Tags {
            tab.marked
                .iter()
                .map(|&i| tab.listing.entries[tab.visible[i]].path.clone())
                .collect()
        } else {
            tab.selected_paths()
        };
        let Some(path) = paths.first().cloned() else {
            self.ops.status = "Select an item first".into();
            return;
        };
        match cmd {
            Command::Tags => self.edit_tags(paths, cx),
            Command::Copy | Command::Cut => {
                let mode = if cmd == Command::Copy {
                    Transfer::Copy
                } else {
                    Transfer::Cut
                };
                let files = (paths, mode);
                if let Err(e) = self.ops.system.publish(&files) {
                    self.ops.failed = true;
                    self.ops.status = format!("FilePika only · Clipboard unavailable: {e}");
                }
                self.ops.shelf.remember(&files, cx);
                self.ops.clipboard = Some(files);
            }
            Command::Rename | Command::Trash => {
                if cmd == Command::Rename && tab.marked.len() != 1 {
                    self.ops.bulk = Some(bulk::Dialog::new(tab.selected_entries()));
                    return;
                }
                let text = if paths.len() > 1 {
                    format!("{} selected items", paths.len())
                } else {
                    path.file_name().unwrap().to_string_lossy().into_owned()
                };
                let end = if tab.listing.entries[tab.visible[tab.selected.unwrap()]].folder {
                    text.len()
                } else {
                    path.file_stem()
                        .map_or(text.len(), |s| s.to_string_lossy().len().min(text.len()))
                };
                self.ops.prompt = Some(Prompt {
                    trash_paths: if cmd == Command::Trash { paths } else { vec![] },
                    command: cmd,
                    path,
                    selection: 0..end,
                    text,
                })
            }
            _ => unreachable!(),
        }
    }

    fn confirm(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.ops.prompt.take() else {
            return;
        };
        let operation = match p.command {
            Command::New => Operation::Create {
                parent: p.path,
                name: p.text,
            },
            Command::Rename => Operation::Rename {
                source: p.path,
                name: p.text,
            },
            Command::Trash => {
                self.start(
                    p.trash_paths.into_iter().map(Operation::Trash).collect(),
                    false,
                    cx,
                );
                return;
            }
            _ => unreachable!(),
        };
        self.start(vec![operation], false, cx)
    }

    fn transfer(
        &mut self,
        paths: Vec<PathBuf>,
        parent: PathBuf,
        mode: Transfer,
        clipboard: bool,
        cx: &mut Context<Self>,
    ) {
        if self.ops.share.is_some()
            || self.ops.studio.is_some()
            || self.ops.network.is_some()
            || self.ops.quick.is_some()
            || self.ops.gallery.is_some()
            || self.ops.assistant.is_some()
            || self.ops.encryption.is_some()
            || self.ops.vault.is_some()
            || self.ops.plugins.is_some()
            || self.ops.archive.is_some()
            || archive_source(&parent, cx).is_some()
        {
            return;
        }
        let mode = if paths.iter().any(|p| archive_source(p, cx).is_some()) {
            Transfer::Copy
        } else {
            mode
        };
        if paths.is_empty()
            || self.ops.prompt.is_some()
            || self.ops.conflict.is_some()
            || self.ops.queue.open
            || (self.ops.running.is_some() && !self.ops.queue.active())
        {
            return;
        }
        self.enqueue(paths, parent, mode, clipboard, cx);
    }
    pub(super) fn import_files(
        &mut self,
        paths: &[PathBuf],
        parent: &std::path::Path,
        cx: &mut Context<Self>,
    ) {
        if (self.ops.running.is_some() && !self.ops.queue.active())
            || self.ops.prompt.is_some()
            || self.ops.encryption.is_some()
            || self.ops.vault.is_some()
            || self.ops.plugins.is_some()
            || self.ops.quick.is_some()
            || self.ops.gallery.is_some()
            || self.ops.assistant.is_some()
            || self.ops.recovery.is_some()
            || self.ops.storage.is_some()
            || self.ops.cleanup.is_some()
            || self.ops.activity.is_some()
            || self.ops.rules.is_some()
            || self.ops.organize.is_some()
            || self.ops.bulk.is_some()
            || self.ops.diff.is_some()
            || self.ops.comparison.is_some()
            || self.ops.analysis.is_some()
            || self.console_visible()
            || self.ops.properties.is_some()
        {
            return;
        }
        match native::normalize(paths) {
            Ok(paths) => self.transfer(paths, parent.to_owned(), Transfer::Copy, false, cx),
            Err(e) => {
                self.ops.failed = true;
                self.ops.status = e.to_string();
                cx.notify();
            }
        }
    }
    pub(super) fn drop_files(
        &mut self,
        paths: &[PathBuf],
        parent: &std::path::Path,
        moving: bool,
        cx: &mut Context<Self>,
    ) {
        if paths
            .iter()
            .any(|p| p == parent || p.parent() == Some(parent))
        {
            return;
        }
        self.transfer(
            paths.to_vec(),
            parent.to_owned(),
            if moving {
                Transfer::Cut
            } else {
                Transfer::Copy
            },
            false,
            cx,
        );
    }
    fn history(&mut self, redo: bool, cx: &mut Context<Self>) {
        if self.ops.running.is_some() || self.ops.prompt.is_some() {
            return;
        }
        let (stack, direction) = if redo {
            (&mut self.ops.redo, Direction::Redo)
        } else {
            (&mut self.ops.undo, Direction::Undo)
        };
        if let Some(batch) = stack.pop() {
            // Do not let a rule immediately move an item restored by Undo.
            if !redo {
                self.ops.watches.clear();
            }
            self.run(
                batch,
                false,
                direction,
                if redo { "Redo · " } else { "Undo · " },
                cx,
            )
        }
    }

    fn start(&mut self, jobs: Vec<Operation>, consume_cut: bool, cx: &mut Context<Self>) {
        if jobs.is_empty() || self.ops.running.is_some() || self.ops.prompt.is_some() {
            return;
        }
        self.run(
            jobs.into_iter().map(Step::from).collect(),
            consume_cut,
            Direction::Forward,
            "",
            cx,
        )
    }

    fn poll_progress(control: &Arc<Control>, cx: &mut Context<Self>) {
        let weak = Arc::downgrade(control);
        cx.spawn(async move |this, cx| {
            while weak.strong_count() > 0 {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(80))
                    .await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        })
        .detach();
    }
    fn run(
        &mut self,
        jobs: Batch,
        consume_cut: bool,
        direction: Direction,
        history_prefix: &'static str,
        cx: &mut Context<Self>,
    ) {
        self.ops.failed = false;
        self.ops.menu = None;
        let control = Arc::new(Control::default());
        if self.ops.queue.active() {
            control.set_limit(self.ops.queue.limit);
        }
        let total = jobs.len();
        self.ops.running = Some(Active {
            control: control.clone(),
            total,
        });
        self.ops.status = match direction {
            Direction::Undo => "Undoing",
            Direction::Redo => "Redoing",
            Direction::Forward => match jobs[0].operation() {
                Operation::Create { .. } => "Creating folder",
                Operation::Rename { .. } => "Renaming",
                Operation::Trash(_) => "Moving to Trash",
                Operation::Paste {
                    mode: Transfer::Copy,
                    ..
                } => "Copying",
                _ => "Moving",
            },
        }
        .into();
        cx.notify();
        Self::poll_progress(&control, cx);
        let recovery_enabled = !cx.global::<Settings>().private && !cfg!(test);
        let interactive = self.ops.queue.active() && direction == Direction::Forward;
        let (prompts, dialogs) = async_channel::bounded(1);
        let task = cx.background_spawn(async move {
            let mut jobs = jobs;
            let mut done = vec![];
            let mut skipped = 0;
            let mut inverse = vec![];
            let result = conflict::execute(
                &mut jobs,
                &control,
                recovery_enabled,
                interactive.then_some(prompts),
                &mut done,
                &mut inverse,
                &mut skipped,
            )
            .await;
            inverse.reverse();
            (jobs, done, inverse, skipped, result)
        });
        cx.spawn(async move |this, cx| {
            while let Ok(dialog) = dialogs.recv().await {
                if this
                    .update(cx, |s, cx| {
                        if s.ops
                            .running
                            .as_ref()
                            .is_some_and(|a| !a.control.cancelled())
                        {
                            s.ops.conflict = Some(dialog);
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    return;
                }
            }
            let (mut jobs, done, inverse, skipped, result) = task.await;
            let completed = done.len();
            let _ = this.update(cx, |s, cx| {
                s.ops.running = None;
                let old_clipboard = s.ops.clipboard.clone();
                // Only completed cuts leave the original clipboard selection.
                if consume_cut
                    && queue::matches_cut(&s.ops.clipboard, &jobs)
                    && let Some((paths, _)) = &mut s.ops.clipboard
                {
                    let mut index = 0;
                    paths.retain(|_| {
                        let keep = done.binary_search(&index).is_err();
                        index += 1;
                        keep
                    });
                    if paths.is_empty() {
                        s.ops.clipboard = None;
                    }
                }
                if completed > 0 {
                    if direction == Direction::Forward {
                        s.ops.redo.clear();
                        if matches!(jobs[0].operation(), Operation::Trash(_)) {
                            s.ops.undo.clear();
                        }
                    }
                    s.record_activity(&jobs, &done, history_prefix, cx);
                    s.finished(done.iter().map(|&i| jobs[i].committed_operation()), cx);
                    if direction == Direction::Redo {
                        for output in &inverse {
                            s.ops
                                .redo
                                .iter_mut()
                                .rev()
                                .flatten()
                                .any(|step| step.rebind_output(output));
                        }
                    }
                    if !inverse.is_empty() {
                        let stack = if direction == Direction::Undo {
                            &mut s.ops.redo
                        } else {
                            &mut s.ops.undo
                        };
                        if stack.len() >= 50 {
                            stack.remove(0);
                        }
                        stack.push(inverse);
                    }
                }
                // Failed or cancelled history items can be retried without repeating committed steps.
                if direction != Direction::Forward {
                    jobs.drain(..completed);
                }
                if !jobs.is_empty() {
                    match direction {
                        Direction::Undo => s.ops.undo.push(jobs),
                        Direction::Redo => s.ops.redo.push(jobs),
                        _ => (),
                    }
                }
                let success = result.is_ok();
                match result {
                    Ok(()) => match direction {
                        Direction::Undo => s.ops.status = format!("Undone · {completed}"),
                        Direction::Redo => s.ops.status = format!("Redone · {completed}"),
                        _ if skipped > 0 => {
                            s.ops.status = format!("{completed} completed · {skipped} skipped")
                        }
                        _ if total > 1 => s.ops.status = format!("{completed} items completed"),
                        _ => (),
                    },
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {
                        s.ops.status = format!("Cancelled · {completed}/{total} completed");
                    }
                    Err(e) => {
                        s.ops.failed = true;
                        s.ops.status = match e.kind() {
                            std::io::ErrorKind::AlreadyExists => {
                                "Name already exists. Nothing was replaced.".into()
                            }
                            std::io::ErrorKind::CrossesDevices => {
                                "Use Copy between drives. Source unchanged.".into()
                            }
                            _ => e.to_string(),
                        };
                        if total > 1 {
                            s.ops.status =
                                format!("{completed}/{total} completed. {}", s.ops.status);
                        }
                    }
                }
                if let Err(e) = s.ops.system.reconcile(&old_clipboard, &s.ops.clipboard) {
                    s.ops
                        .status
                        .push_str(&format!(" · Clipboard not updated: {e}"));
                }
                s.finish_transfer(success, cx);
                cx.notify()
            });
        })
        .detach();
    }
    // Apply only committed changes and reload each affected tab once per batch.
    fn finished(&mut self, jobs: impl Iterator<Item = Operation>, cx: &mut Context<Self>) {
        use std::collections::{HashMap, HashSet};
        let mut changed = HashSet::new();
        let mut moves = HashMap::new();
        let mut removed = HashSet::new();
        for job in jobs {
            self.ops.status = match job {
                Operation::Create { parent, .. } => {
                    changed.insert(parent);
                    "Folder created"
                }
                Operation::Rename { source, name } => {
                    let to = source.with_file_name(name);
                    changed.insert(to.parent().unwrap().to_owned());
                    moves.insert(source, to);
                    "Renamed"
                }
                Operation::Relocate { source, target } => {
                    changed.insert(source.parent().unwrap().to_owned());
                    changed.insert(target.parent().unwrap().to_owned());
                    moves.insert(source, target);
                    "Moved"
                }
                Operation::RemoveEmpty(path) | Operation::Trash(path) => {
                    changed.insert(path.parent().unwrap().to_owned());
                    removed.insert(path);
                    "Moved to Trash"
                }
                Operation::Paste {
                    source,
                    parent,
                    mode,
                } => {
                    changed.insert(parent.clone());
                    if mode == Transfer::Cut {
                        changed.insert(source.parent().unwrap().to_owned());
                        let to = parent.join(source.file_name().unwrap());
                        moves.insert(source, to);
                        "Moved"
                    } else {
                        "Copied"
                    }
                }
            }
            .into();
        }
        if let Some((paths, _)) = &mut self.ops.clipboard {
            paths.retain_mut(|path| {
                if path.ancestors().any(|a| removed.contains(a)) {
                    return false;
                }
                if let Some((from, to)) = path.ancestors().find_map(|a| moves.get_key_value(a)) {
                    let rest = path.strip_prefix(from).unwrap();
                    *path = if rest.as_os_str().is_empty() {
                        to.clone()
                    } else {
                        to.join(rest)
                    };
                }
                true
            });
            if paths.is_empty() {
                self.ops.clipboard = None
            }
        }
        if !moves.is_empty() || !removed.is_empty() {
            self.ops.shelf.reconcile(&moves, &removed);
            cx.global_mut::<Library>().reconcile(&moves, &removed);
        }
        for pane in &self.panes {
            pane.update(cx, |b, cx| {
                for i in 0..b.tabs.len() {
                    let tab = &mut b.tabs[i];
                    let old = tab.history.current().to_owned();
                    tab.history.apply_moves(&moves);
                    if let Some(path) = old.ancestors().find(|a| removed.contains(*a)) {
                        tab.history.visit(path.parent().unwrap().to_owned());
                    }
                    if changed.contains(&old)
                        || old != tab.history.current()
                        || (tab.recursive && changed.iter().any(|path| path.starts_with(&old)))
                    {
                        b.load_at(i, cx)
                    }
                }
            });
        }
    }
}
pub(super) fn button(id: &'static str, label: &'static str, t: Palette) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(|| id.into())
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .h(px(30.))
        .px_3()
        .rounded_md()
        .cursor_pointer()
        .hover(move |el| el.bg(rgb(t.hover)))
        .child(label)
}
impl Workspace {
    pub(super) fn show_menu(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        if self.ops.running.is_none() && self.ops.prompt.is_none() {
            self.ops.menu = Some(pos);
            cx.notify()
        }
    }

    pub(super) fn context_menu(
        &self,
        window: &Window,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let pos = self.ops.menu?;
        let tab = self.panes[self.active].read(cx).current();
        let count = tab.marked.len();
        let folder = count == 1
            && tab
                .selected
                .is_some_and(|i| tab.listing.entries[tab.visible[i]].folder);
        let mut options = vec![];
        if count == 1 {
            options.push(("Open", "Enter", None));
        }
        if count == 1 && !folder {
            options.push(("Quick Look", "Space", None));
        }
        if folder {
            options.push(("Open in new tab", "Ctrl+Enter", None));
        }
        if folder || count == 0 {
            options.push(("Open in Terminal", if folder { "" } else { "Ctrl+`" }, None));
        }
        let lib = cx.global::<Library>();
        options.push((lib.favorite_action(tab), "Ctrl+Shift+D", None));
        if count == 0 || folder {
            let target = if folder {
                let entry = &tab.listing.entries[tab.visible[tab.selected.unwrap()]];
                Saved::item(entry.path.clone(), true)
            } else {
                Saved::bookmark(tab)
            };
            let label = if lib.items(Section::Bookmarks).contains(&target) {
                "Remove bookmark"
            } else {
                "Bookmark folder"
            };
            options.push((label, if folder { "" } else { "Ctrl+D" }, None));
        }
        if count > 0 {
            options.extend([
                ("Copy", "Ctrl+C", Some(Command::Copy)),
                ("Cut", "Ctrl+X", Some(Command::Cut)),
            ]);
            let rename = if count > 1 {
                "Bulk rename…"
            } else {
                "Rename"
            };
            options.push(("Tags & colors…", "Ctrl+Shift+G", Some(Command::Tags)));
            options.push((rename, "F2", Some(Command::Rename)));
            options.push(("Move to Trash", "Del", Some(Command::Trash)));
        }
        options.push((
            "Paste here",
            if tab.recursive { "" } else { "Ctrl+V" },
            Some(Command::Paste),
        ));
        options.push(("New folder", "Ctrl+Shift+N", Some(Command::New)));
        if !tab.visible.is_empty() {
            options.push(("Select all", "Ctrl+A", None));
        }
        if count <= 1 {
            options.push(("Properties", "Alt+Enter", None));
        }
        options.push(("Refresh", "F5", None));
        if archive_source(tab.history.current(), cx).is_some() {
            options.retain(|(label, _, _)| {
                matches!(
                    *label,
                    "Open"
                        | "Quick Look"
                        | "Open in new tab"
                        | "Copy"
                        | "Select all"
                        | "Properties"
                        | "Refresh"
                )
            });
        } else if count > 0 {
            if !folder && count == 1 && archive::Format::detect(&tab.selected_paths()[0]).is_some()
            {
                options.push(("Extract here", "", None));
                options.push(("Extract to…", "", None));
            }
            if count == 1 {
                options.push(("Versions & backup", "", None));
            }
            if count == 2 && tab.selected_entries().iter().all(|entry| !entry.folder) {
                options.push(("Compare files", "Shift+F7", None));
            }
            if count == 1
                && !folder
                && !tab.recursive
                && crate::conversion::kind(&tab.selected_paths()[0])
                    == Some(crate::conversion::Kind::Image)
            {
                options.push(("FilePika Lens", "Find similar", None));
                options.push(("Detect objects & faces", "Offline", None));
            }
            options.push(("Add to Shelf", "", None));
            if count == 1 && !folder {
                options.push((
                    if parts::manifest(&tab.selected_paths()[0]) {
                        "Merge parts…"
                    } else {
                        "Split file…"
                    },
                    "",
                    None,
                ));
            }
            options.push(("Compress…", "ZIP / 7z", None));
            if !folder
                && tab
                    .selected_paths()
                    .iter()
                    .all(|p| crate::conversion::kind(p).is_some())
            {
                options.push(("Convert to…", "Ctrl+Shift+M", None));
            }
            options.push(("Secure Vault", "Ctrl+Shift+U", None));
            options.push(("Local AI Assistant", "Ctrl+Shift+I", None));
            options.push(("FilePika Connect", "Ctrl+Shift+S", None));
            let encrypted = count == 1 && !folder && encryption::is_age(&tab.selected_paths()[0]);
            options.push((
                if encrypted {
                    "Decrypt…"
                } else {
                    "Encrypt…"
                },
                "age",
                None,
            ));
            options.push(("Plugins…", "", None));
        }
        let size = window.viewport_size();
        let height = ((f32::from(size.height) - 24.) / options.len() as f32).clamp(20., 34.);
        let left = pos.x.min(size.width - px(286.)).max(px(0.));
        let top = pos
            .y
            .min(size.height - px(height * options.len() as f32 + 24.))
            .max(px(0.));
        let mut menu = div()
            .absolute()
            .left(left)
            .top(top)
            .w(px(280.))
            .flex()
            .flex_col()
            .p_1()
            .bg(rgb(t.surface))
            .text_color(rgb(t.text))
            .rounded_lg()
            .shadow_lg()
            .border_1()
            .border_color(rgb(t.line))
            .occlude()
            .on_mouse_down_out(cx.listener(|s, _, _, cx| {
                s.ops.menu = None;
                cx.notify()
            }));
        for (index, (label, hint, action)) in options.into_iter().enumerate() {
            menu = menu.child(
                div()
                    .id(("menu", index))
                    .debug_selector(|| format!("menu-{label}"))
                    .h(px(height))
                    .px_3()
                    .rounded_md()
                    .flex()
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .hover(move |el| el.bg(rgb(t.hover)))
                    .when(action == Some(Command::Trash), |el| {
                        el.text_color(rgb(t.error))
                    })
                    .child(label)
                    .child(div().text_xs().text_color(rgb(t.muted)).child(hint))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.ops.menu = None;
                        cx.notify();
                        if matches!(label, "Compress…" | "Extract here" | "Extract to…") {
                            s.archive_action(label, cx);
                            return;
                        }
                        if label == "Versions & backup" {
                            s.open_recovery(true, cx);
                            return;
                        }
                        if label == "Compare files" {
                            s.compare_selected(cx);
                            return;
                        }
                        if label == "Convert to…" {
                            s.open_studio(cx);
                            return;
                        }
                        if label == "Detect objects & faces" {
                            s.open_detector(cx);
                            return;
                        }
                        if label == "FilePika Lens" {
                            s.open_lens(cx);
                            return;
                        }
                        if label == "Add to Shelf" {
                            s.add_selection(cx);
                            return;
                        }
                        if matches!(label, "Split file…" | "Merge parts…") {
                            s.open_parts(cx);
                            return;
                        }
                        if label == "Secure Vault" {
                            s.open_vault(cx);
                            return;
                        }
                        if label == "Local AI Assistant" {
                            s.open_assistant(cx);
                            return;
                        }
                        if label == "FilePika Connect" {
                            s.open_share(None, cx);
                            return;
                        }
                        if label == "Quick Look" {
                            s.quick_open(cx);
                            return;
                        }
                        if label == "Plugins…" {
                            s.open_plugins(cx);
                            return;
                        }
                        if matches!(label, "Encrypt…" | "Decrypt…") {
                            s.open_encryption(cx);
                            return;
                        }
                        if label == "Open in Terminal" {
                            s.open_terminal(folder, cx);
                            return;
                        }
                        if label == "Properties" {
                            s.show_properties(cx);
                            return;
                        }
                        if let Some(cmd) = action {
                            s.command(cmd, cx);
                            return;
                        }
                        s.panes[s.active].update(cx, |b, cx| {
                            match label {
                                "Add to favorites" | "Remove from favorites" => {
                                    b.toggle_favorites(cx)
                                }
                                "Bookmark folder" | "Remove bookmark" if folder => {
                                    let tab = b.current();
                                    if let Some(i) = tab.selected {
                                        let item = &tab.listing.entries[tab.visible[i]];
                                        if item.folder {
                                            cx.global_mut::<Library>().toggle_bookmark(
                                                Saved::item(item.path.clone(), true),
                                            );
                                        }
                                    }
                                }
                                "Bookmark folder" | "Remove bookmark" => b.toggle_bookmark(cx),
                                "Select all" => b.current_mut().select_all(),
                                "Refresh" => b.load(cx),
                                "Open" => {
                                    if let Some(i) = b.current().selected {
                                        b.open(i, cx)
                                    }
                                }
                                "Open in new tab" => {
                                    if let Some(i) = b.current().selected {
                                        b.open_folder_tab(i, cx)
                                    }
                                }
                                _ => (),
                            }
                            cx.notify()
                        });
                    })),
            );
        }
        Some(menu)
    }
    pub(super) fn command_bar(&self, t: Palette, cx: &mut Context<Self>) -> Div {
        let count = self.panes[self.active].read(cx).current().marked.len();
        let mut bar = div()
            .flex()
            .items_center()
            .gap_1()
            .h(px(44.))
            .px_3()
            .flex_shrink_0()
            .bg(rgb(t.rail))
            .border_b_1()
            .border_color(rgb(t.line));
        if let Some(active) = &self.ops.running {
            let p = active.control.snapshot();
            let stopping = active.control.cancelled();
            let detail = if p.size > 0 {
                format!(
                    "{} / {}  ·  {}%",
                    view::bytes(p.bytes),
                    view::bytes(p.size),
                    p.bytes.saturating_mul(100) / p.size
                )
            } else if p.bytes > 0 {
                view::bytes(p.bytes)
            } else {
                String::new()
            };
            let fraction = if p.size > 0 {
                p.bytes as f32 / p.size as f32
            } else {
                0.
            };
            let percent = (p.item.saturating_sub(1) as f32 + fraction) / active.total as f32;
            return bar
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .text_xs()
                                .child(format!(
                                    "{}  {}/{}",
                                    if active.control.paused() {
                                        "Paused"
                                    } else {
                                        self.ops.queue.label().unwrap_or(&self.ops.status)
                                    },
                                    p.item.max(1),
                                    active.total
                                ))
                                .child(div().flex_1().min_w_0().truncate().child(p.name))
                                .child(detail),
                        )
                        .child(
                            div()
                                .w_full()
                                .h(px(4.))
                                .rounded_full()
                                .bg(rgb(t.line))
                                .child(
                                    div()
                                        .h_full()
                                        .rounded_full()
                                        .bg(rgb(t.accent))
                                        .w(relative(percent.min(1.))),
                                ),
                        ),
                )
                .when(self.ops.queue.active(), |bar| {
                    let mut bar = bar;
                    for cmd in [Command::Copy, Command::Cut, Command::Paste] {
                        bar = bar.child(
                            button(cmd.label(), cmd.label(), t)
                                .on_click(cx.listener(move |s, _, _, cx| s.command(cmd, cx))),
                        );
                    }
                    bar.child(self.queue_button(t, cx))
                })
                .child(
                    button("Cancel", if stopping { "Stopping…" } else { "Cancel" }, t).on_click(
                        cx.listener(|s, _, _, cx| {
                            if let Some(active) = &s.ops.running {
                                active.control.cancel();
                                cx.notify();
                            }
                        }),
                    ),
                );
        }
        if self.ops.queue.waiting() > 0 {
            bar = bar.child(self.queue_button(t, cx));
        }
        bar = bar.child(
            button("commands", "Commands", t)
                .bg(rgb(t.surface))
                .text_color(rgb(t.accent))
                .on_click(cx.listener(|s, _, _, cx| s.open_palette(cx))),
        );
        if self.split {
            bar = bar
                .child(
                    button(
                        "pane-grid",
                        if self.quad { "Two panes" } else { "Four panes" },
                        t,
                    )
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.panes[s.active].update(cx, |_, cx| cx.emit(PaneEvent::Quad))
                    })),
                )
                .child(
                    button("compare", "Compare", t)
                        .on_click(cx.listener(|s, _, _, cx| s.compare_folders(cx))),
                );
        }
        for (label, redo, enabled) in [
            ("Undo", false, !self.ops.undo.is_empty()),
            ("Redo", true, !self.ops.redo.is_empty()),
        ] {
            bar = bar.child(
                button(label, label, t)
                    .when(!enabled, |el| el.opacity(0.45).cursor_default())
                    .when(enabled, |el| {
                        el.on_click(cx.listener(move |s, _, _, cx| s.history(redo, cx)))
                    }),
            );
        }
        for cmd in [
            Command::New,
            Command::Copy,
            Command::Cut,
            Command::Paste,
            Command::Rename,
            Command::Trash,
        ] {
            let enabled = self.ops.running.is_none()
                && match cmd {
                    Command::New => true,
                    Command::Paste => true,
                    _ => count > 0,
                };
            bar = bar.child(
                button(cmd.label(), cmd.label(), t)
                    .when(cmd == Command::New, |el| el.text_color(rgb(t.accent)))
                    .when(cmd == Command::Trash, |el| el.text_color(rgb(t.error)))
                    .when(!enabled, |el| el.opacity(0.45).cursor_default())
                    .when(enabled, |el| {
                        el.on_click(cx.listener(move |s, _, _, cx| s.command(cmd, cx)))
                    }),
            );
        }
        if let Some(label) = self.updates.badge() {
            bar = bar.child(
                button("update-badge", label, t)
                    .text_color(rgb(t.accent))
                    .on_click(cx.listener(|s, _, _, cx| s.open_updates(cx))),
            );
        }
        let mut status = self.ops.status.clone();
        if self.ops.running.is_none()
            && !self.ops.failed
            && let Some((paths, mode)) = &self.ops.clipboard
        {
            if !status.is_empty() {
                status.push_str("  ·  ")
            }
            status.push_str(&format!(
                "{mode:?}  {}",
                if paths.len() == 1 {
                    paths[0].file_name().unwrap().to_string_lossy().into_owned()
                } else {
                    format!("{} items", paths.len())
                }
            ));
        }
        bar.child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_right()
                .text_xs()
                .text_color(rgb(if self.ops.failed { t.error } else { t.muted }))
                .child(status),
        )
    }

    pub(super) fn dialog(&self, t: Palette, cx: &mut Context<Self>) -> Option<Div> {
        if let Some(p) = &self.ops.parts {
            return Some(p.card(t, cx));
        }
        if let Some(p) = &self.ops.vault {
            return Some(p.card(
                t,
                cx,
                #[cfg(any(windows, target_os = "macos"))]
                self.ops.quick_unlock.as_ref(),
            ));
        }
        if self.ops.conflict.is_some() {
            return self.conflict_card(t, cx);
        }
        if let Some(panel) = &self.ops.assistant {
            return Some(panel.card(t, cx));
        }
        if let Some(panel) = &self.ops.cleanup {
            return Some(panel.card(t, cx));
        }
        if let Some(panel) = &self.ops.storage {
            return Some(panel.card(t, cx));
        }
        if let Some(panel) = &self.ops.studio {
            return Some(panel.card(t, cx));
        }
        if let Some(panel) = &self.ops.share {
            return Some(panel.card(t, cx));
        }
        if let Some(panel) = &self.ops.developer {
            return Some(panel.card(t, cx));
        }
        if let Some(manager) = &self.layouts {
            return Some(self.layout_card(manager, t, cx));
        }
        if let Some(look) = &self.ops.quick {
            return Some(look.card(t, cx));
        }
        if let Some(p) = &self.ops.gallery {
            return Some(p.card(t, cx));
        }
        if let Some(d) = &self.ops.encryption {
            return Some(d.card(t, cx));
        }
        if let Some(d) = &self.ops.plugins {
            return Some(d.card(t, cx));
        }
        if let Some(filter) = &self.ops.activity {
            return Some(self.activity_card(filter, t, cx));
        }
        if let Some(panel) = &self.ops.rules {
            return Some(self.rules_card(panel, t, cx));
        }
        if let Some(dialog) = &self.ops.organize {
            return Some(dialog.card(t, cx));
        }
        if self.ops.instant.visible {
            return Some(self.instant_card(t, cx));
        }
        if self.ops.queue.open {
            return Some(self.queue_card(t, cx));
        }
        if self.console_visible() {
            return self.console_card(t, cx);
        }
        if self.ops.analysis.is_some() {
            return self.analysis_card(t, cx);
        }
        if let Some(v) = &self.ops.diff {
            return Some(v.card(
                self.ops.comparison.is_some() || self.ops.recovery.is_some(),
                t,
                cx,
            ));
        }
        if let Some(p) = &self.ops.recovery {
            return Some(p.card(t, cx));
        }
        if self.ops.comparison.is_some() {
            return self.comparison_card(t, cx);
        }
        if self.ops.network.is_some() {
            return self.network_card(t, cx);
        }
        if self.ops.palette.is_some() {
            return self.palette_card(t, cx);
        }
        if self.ops.archive.is_some() {
            return self.archive_dialog(t, cx);
        }
        if self.ops.bulk.is_some() {
            return self.bulk_dialog(t, cx);
        }
        if self.ops.properties.is_some() {
            return self.properties_card(t, cx);
        }
        let p = self.ops.prompt.as_ref()?;
        let trash = p.command == Command::Trash;
        let heading = if trash {
            "Move to Trash?"
        } else {
            p.command.label()
        };
        let mut card = div()
            .flex()
            .flex_col()
            .gap_3()
            .bg(rgb(t.canvas))
            .border_1()
            .border_color(rgb(t.line))
            .shadow_lg()
            .rounded_xl()
            .w(px(470.))
            .p_5()
            .child(div().text_lg().font_weight(FontWeight::BOLD).child(heading))
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(t.muted))
                    .truncate()
                    .child(p.path.display().to_string()),
            );
        if trash {
            card = card
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(p.text.clone()),
                )
                .children(p.trash_paths.iter().skip(1).take(3).map(|path| {
                    div()
                        .truncate()
                        .child(path.file_name().unwrap().to_string_lossy().into_owned())
                }))
                .when(p.trash_paths.len() > 4, |el| {
                    el.child(format!("… and {} more", p.trash_paths.len() - 4))
                })
                .child("The selection and its contents will move to system Trash. This clears undo and redo history. Restore items from system Trash.");
        } else {
            card = card.child(p.input(t)).child(
                div()
                    .text_xs()
                    .text_color(rgb(t.muted))
                    .child("Type a name or paste text. Enter to confirm, Esc to cancel."),
            );
        }
        card = card.child(
            div()
                .flex()
                .justify_end()
                .gap_2()
                .child(
                    button("cancel", "Cancel", t).on_click(cx.listener(|s, _, _, cx| {
                        s.ops.prompt = None;
                        cx.notify()
                    })),
                )
                .child(
                    button("confirm", if trash { "Move to Trash" } else { "Save" }, t)
                        .text_color(rgb(if trash { t.error } else { t.accent }))
                        .bg(rgb(t.surface))
                        .on_click(cx.listener(|s, _, _, cx| s.confirm(cx))),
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
    use super::Workspace;
    use gpui::{Modifiers, MouseButton, TestAppContext, point, px};

    fn fixture() -> tempfile::TempDir {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir(tmp.path().join("out")).unwrap();
        for name in ["a", "b", "c"] {
            fs::write(tmp.path().join(name), name).unwrap();
        }
        tmp
    }

    #[gpui::test]
    fn cancel_button_and_escape_signal_active_job(cx: &mut TestAppContext) {
        let tmp = fixture();
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(tmp.path().to_owned(), w, cx));
        for keyboard in [false, true] {
            let control = super::Arc::new(super::Control::default());
            ws.update(cx, |s, cx| {
                s.ops.running = Some(super::Active {
                    control: control.clone(),
                    total: 3,
                });
                cx.notify();
            });
            cx.run_until_parked();
            if keyboard {
                cx.simulate_keystrokes("escape");
            } else {
                let cancel = cx.debug_bounds("Cancel").unwrap().center();
                cx.simulate_click(cancel, Modifiers::none());
            }
            assert!(control.cancelled());
        }
    }

    #[gpui::test]
    fn history_shortcuts_and_branching(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(tmp.path().to_owned(), w, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("ctrl-shift-n a enter");
        cx.run_until_parked();
        cx.simulate_keystrokes("down f2 b enter");
        cx.run_until_parked();
        assert!(tmp.path().join("b").exists());
        let undo = cx.debug_bounds("Undo").unwrap().center();
        cx.simulate_click(undo, Modifiers::none());
        cx.run_until_parked();
        assert!(tmp.path().join("a").exists());
        cx.simulate_keystrokes("ctrl-z");
        cx.run_until_parked();
        assert!(!tmp.path().join("a").exists());
        cx.simulate_keystrokes("ctrl-y");
        cx.run_until_parked();
        assert!(tmp.path().join("a").exists());
        cx.simulate_keystrokes("ctrl-shift-z");
        cx.run_until_parked();
        assert!(tmp.path().join("b").exists());
        cx.simulate_keystrokes("ctrl-z");
        cx.run_until_parked();
        cx.simulate_keystrokes("ctrl-shift-n c enter");
        cx.run_until_parked();
        ws.read_with(cx, |s, _| assert!(s.ops.redo.is_empty()));
    }

    #[gpui::test]
    fn batch_move_undo_retries_only_conflicted_items(cx: &mut TestAppContext) {
        let tmp = fixture();
        let (_ws, cx) = cx.add_window_view(|w, cx| Workspace::new(tmp.path().to_owned(), w, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("down down shift-down ctrl-x up up enter ctrl-v");
        cx.run_until_parked();
        assert!(tmp.path().join("out/a").exists());
        assert!(tmp.path().join("out/b").exists());
        fs::write(tmp.path().join("a"), "existing").unwrap();
        cx.simulate_keystrokes("ctrl-z");
        cx.run_until_parked();
        assert_eq!(
            fs::read_to_string(tmp.path().join("a")).unwrap(),
            "existing"
        );
        assert!(tmp.path().join("b").exists());
        fs::rename(tmp.path().join("a"), tmp.path().join("other")).unwrap();
        cx.simulate_keystrokes("ctrl-z");
        cx.run_until_parked();
        assert_eq!(fs::read_to_string(tmp.path().join("a")).unwrap(), "a");
        cx.simulate_keystrokes("ctrl-y");
        cx.run_until_parked();
        assert!(tmp.path().join("out/a").exists());
        assert!(tmp.path().join("b").exists());
    }

    #[gpui::test]
    fn selection_and_context_actions(cx: &mut TestAppContext) {
        let tmp = fixture();
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(tmp.path().to_owned(), w, cx));
        cx.run_until_parked();
        let a = cx.debug_bounds("row-1").unwrap().center();
        let c = cx.debug_bounds("row-3").unwrap().center();
        cx.simulate_click(a, Modifiers::none());
        cx.simulate_click(
            c,
            Modifiers {
                shift: true,
                ..Modifiers::none()
            },
        );
        ws.read_with(cx, |s, cx| {
            assert_eq!(s.panes[s.active].read(cx).current().marked.len(), 3)
        });
        let b = cx.debug_bounds("row-2").unwrap().center();
        cx.simulate_click(
            b,
            Modifiers {
                control: true,
                ..Modifiers::none()
            },
        );
        cx.simulate_mouse_down(a, MouseButton::Right, Modifiers::none());
        cx.simulate_mouse_up(a, MouseButton::Right, Modifiers::none());
        cx.run_until_parked();
        assert!(cx.debug_bounds("menu-Rename").is_none());
        let pos = cx.debug_bounds("menu-Copy").unwrap().center();
        cx.simulate_click(pos, Modifiers::none());
        cx.run_until_parked();
        ws.read_with(cx, |s, _| {
            assert_eq!(
                s.ops.clipboard.as_ref().unwrap().0,
                [tmp.path().join("a"), tmp.path().join("c")]
            )
        });
        cx.simulate_keystrokes("ctrl-a delete");
        ws.read_with(cx, |s, _| {
            assert_eq!(s.ops.prompt.as_ref().unwrap().trash_paths.len(), 4)
        });
        cx.simulate_keystrokes("escape");
    }

    #[gpui::test]
    fn partial_cut_retains_remaining_paths(cx: &mut TestAppContext) {
        let tmp = fixture();
        fs::write(tmp.path().join("out/b"), "existing").unwrap();
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(tmp.path().to_owned(), w, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("down down shift-down shift-down ctrl-x");
        let pos = cx.debug_bounds("row-0").unwrap().center();
        cx.simulate_click(pos, Modifiers::none());
        cx.simulate_keystrokes("enter ctrl-v");
        cx.run_until_parked();
        assert!(cx.debug_bounds("conflict-cancel").is_some());
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(tmp.path().join("out/a").exists());
        assert!(!tmp.path().join("a").exists());
        assert_eq!(
            fs::read_to_string(tmp.path().join("out/b")).unwrap(),
            "existing"
        );
        ws.read_with(cx, |s, _| {
            assert_eq!(
                s.ops.clipboard.as_ref().unwrap().0,
                [tmp.path().join("b"), tmp.path().join("c")]
            )
        });
    }

    #[gpui::test]
    fn paste_from_another_app_without_internal_selection(cx: &mut TestAppContext) {
        let src = tempfile::tempdir().unwrap();
        let dest = tempfile::tempdir().unwrap();
        let file = src.path().join("sample.txt");
        fs::write(&file, "from clipboard").unwrap();
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(dest.path().to_owned(), w, cx));
        cx.run_until_parked();
        ws.update(cx, |w, _| {
            assert!(w.ops.clipboard.is_none());
            w.ops
                .system
                .publish(&(vec![file.clone()], super::Transfer::Copy))
                .unwrap();
        });
        cx.simulate_keystrokes("ctrl-v");
        cx.run_until_parked();
        assert_eq!(
            fs::read_to_string(dest.path().join("sample.txt")).unwrap(),
            "from clipboard"
        );
        assert!(file.exists());
        fs::write(dest.path().join("sample.txt"), "existing").unwrap();
        cx.simulate_keystrokes("ctrl-v");
        cx.run_until_parked();
        assert_eq!(
            fs::read_to_string(dest.path().join("sample.txt")).unwrap(),
            "existing"
        );
        ws.read_with(cx, |w, _| assert!(w.ops.conflict.is_some()));
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert_eq!(
            fs::read(dest.path().join("sample.txt")).unwrap(),
            b"existing"
        );
    }
    #[gpui::test]
    fn external_drops_copy_to_folder_and_background(cx: &mut TestAppContext) {
        use gpui::{ExternalPaths, FileDropEvent};
        let tmp = fixture();
        let src = tempfile::tempdir().unwrap();
        let paths = [src.path().join("one.txt"), src.path().join("two.txt")];
        for path in &paths {
            fs::write(path, "external").unwrap();
        }
        let (_ws, cx) = cx.add_window_view(|w, cx| Workspace::new(tmp.path().to_owned(), w, cx));
        cx.run_until_parked();
        for (row, dir) in [("row-0", "out"), ("row-1", "")] {
            let position = cx.debug_bounds(row).unwrap().center();
            cx.simulate_event(FileDropEvent::Entered {
                position,
                paths: ExternalPaths(paths.clone().into_iter().collect()),
            });
            cx.simulate_event(FileDropEvent::Pending { position });
            cx.simulate_event(FileDropEvent::Submit { position });
            cx.run_until_parked();
            for path in &paths {
                assert!(path.exists());
                let target = tmp.path().join(dir).join(path.file_name().unwrap());
                assert_eq!(fs::read_to_string(target).unwrap(), "external");
            }
        }
    }

    #[gpui::test]
    fn drag_selection_to_folder(cx: &mut TestAppContext) {
        let tmp = fixture();
        let (_ws, cx) = cx.add_window_view(|w, cx| Workspace::new(tmp.path().to_owned(), w, cx));
        cx.run_until_parked();
        let src = cx.debug_bounds("row-1").unwrap().center();
        let dst = cx.debug_bounds("row-0").unwrap().center();
        cx.simulate_click(src, Modifiers::none());
        cx.simulate_keystrokes("shift-down");
        let left = MouseButton::Left;
        cx.simulate_mouse_down(src, left, Modifiers::none());
        cx.simulate_mouse_move(point(src.x + px(12.), src.y), left, Modifiers::none());
        cx.simulate_mouse_move(dst, left, Modifiers::none());
        cx.simulate_mouse_up(dst, left, Modifiers::none());
        cx.run_until_parked();
        for name in ["a", "b"] {
            assert!(tmp.path().join(name).exists());
            assert!(tmp.path().join("out").join(name).exists());
        }
        assert!(!tmp.path().join("out/c").exists());

        // Starting a drag outside the selection transfers only that row.
        let c = cx.debug_bounds("row-3").unwrap().center();
        let shift = Modifiers {
            shift: true,
            ..Modifiers::none()
        };
        cx.simulate_mouse_down(c, left, Modifiers::none());
        cx.simulate_mouse_move(point(c.x + px(12.), c.y), left, Modifiers::none());
        cx.simulate_mouse_move(dst, left, shift);
        cx.simulate_mouse_up(dst, left, shift);
        cx.run_until_parked();
        assert!(!tmp.path().join("c").exists());
        assert!(tmp.path().join("out/c").exists());
        assert!(tmp.path().join("a").exists());
    }
    use std::fs;

    #[gpui::test]
    fn create_rename_and_cancel_trash(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(tmp.path().to_owned(), w, cx));
        let pos = cx.debug_bounds("New folder").unwrap().center();
        cx.simulate_click(pos, Modifiers::none());
        cx.run_until_parked();
        assert!(cx.debug_bounds("confirm").is_some());
        cx.simulate_keystrokes("a b c enter");
        cx.run_until_parked();
        assert!(tmp.path().join("abc").is_dir());
        cx.simulate_keystrokes("down f2 d e f enter");
        cx.run_until_parked();
        assert!(tmp.path().join("def").is_dir());
        assert!(!tmp.path().join("abc").exists());
        cx.simulate_keystrokes("down delete");
        cx.run_until_parked();
        assert!(cx.debug_bounds("cancel").is_some());
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(tmp.path().join("def").is_dir());
        ws.read_with(cx, |s, cx| {
            assert!(s.ops.prompt.is_none());
            assert!(s.panes[0].read(cx).current().query.is_empty());
        });
    }

    #[gpui::test]
    fn rename_updates_inactive_tabs_and_keeps_extensions(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let folder = tmp.path().join("old");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("file.txt"), "hello").unwrap();
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(tmp.path().to_owned(), w, cx));
        cx.simulate_keystrokes("down ctrl-enter ctrl-1 f2 n e w enter");
        cx.run_until_parked();
        cx.simulate_keystrokes("ctrl-2");
        ws.read_with(cx, |s, cx| {
            assert_eq!(
                s.panes[0].read(cx).current().history.current(),
                tmp.path().join("new")
            );
        });
        cx.simulate_keystrokes("down f2 n o t e enter");
        cx.run_until_parked();
        assert_eq!(
            fs::read_to_string(tmp.path().join("new/note.txt")).unwrap(),
            "hello"
        );
    }

    #[gpui::test]
    fn copy_cut_across_panes(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("out");
        fs::create_dir(&dir).unwrap();
        fs::write(tmp.path().join("a.txt"), "hello").unwrap();
        fs::write(tmp.path().join("b.txt"), "world").unwrap();
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(tmp.path().to_owned(), w, cx));
        cx.simulate_keystrokes("down alt-shift-enter tab down ctrl-c tab ctrl-v");
        cx.run_until_parked();
        assert_eq!(fs::read_to_string(dir.join("a.txt")).unwrap(), "hello");
        assert!(tmp.path().join("a.txt").exists());
        cx.simulate_keystrokes("ctrl-v");
        cx.run_until_parked();
        assert!(ws.read_with(cx, |s, _| s.ops.conflict.is_some()));
        let skip = cx.debug_bounds("conflict-skip").unwrap().center();
        cx.simulate_click(skip, Modifiers::none());
        cx.run_until_parked();
        assert_eq!(fs::read(dir.join("a.txt")).unwrap(), b"hello");
        cx.simulate_keystrokes("tab down ctrl-x tab ctrl-v");
        cx.run_until_parked();
        assert_eq!(fs::read_to_string(dir.join("b.txt")).unwrap(), "world");
        assert!(!tmp.path().join("b.txt").exists());
        ws.read_with(cx, |s, cx| {
            assert!(s.ops.clipboard.is_none());
            assert_eq!(s.panes[0].read(cx).current().visible.len(), 2);
            assert_eq!(s.panes[1].read(cx).current().visible.len(), 2);
        });
    }
}
