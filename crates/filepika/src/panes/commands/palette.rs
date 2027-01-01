use super::*;

#[derive(Clone, Copy)]
enum PaletteAction {
    Studio,
    Share,
    Developer,
    Editor(usize),
    Terminal(bool),
    Console,
    Queue,
    Layouts,
    Network,
    Cloud,
    Settings,
    Updates,
    Split,
    Compare,
    Quad,
    VisualDiff,
    Analyze(Mode),
    Switch,
    Theme,
    Grid,
    Preview,
    Hidden,
    Search,
    InstantSearch,
    ContentSearch,
    QuickLook,
    Activity,
    Recovery,
    Storage,
    Cleanup,
    Gallery,
    Lens,
    Detect,
    Assistant,
    Vault,
    Shelf,
    ClipboardHistory,
    AddShelf,
    Parts,
    Plugins,
    Encryption,
    Automation,
    Choose,
    Parent,
    Refresh,
    NewTab,
    CloseTab,
    Reopen,
    SelectAll,
    Favorite,
    Bookmark,
    Properties,
    History(bool),
    File(Command),
    Archive(&'static str),
}

#[derive(Clone, Copy)]
struct Entry {
    label: &'static str,
    shortcut: &'static str,
    action: PaletteAction,
}

#[derive(Default)]
pub(super) struct Picker {
    query: String,
    index: usize,
}
impl Picker {
    fn filter(&self, mut entries: Vec<Entry>) -> Vec<Entry> {
        let query = self.query.to_lowercase();
        let query = query.trim();
        entries.retain(|e| {
            let label = e.label.to_lowercase();
            query.split_whitespace().all(|word| label.contains(word))
        });
        entries.sort_by_key(|e| !e.label.to_lowercase().starts_with(query));
        entries
    }
}
impl Workspace {
    pub(super) fn open_palette(&mut self, cx: &mut Context<Self>) {
        self.ops.menu = None;
        self.ops.palette = Some(Picker::default());
        cx.notify()
    }
    fn entries(&self, cx: &App) -> Vec<Entry> {
        use PaletteAction::*;
        let b = self.panes[self.active].read(cx);
        let tab = b.current();
        let count = tab.marked.len();
        let writable = archive_source(tab.history.current(), cx).is_none();
        let mut entries = Vec::new();
        let mut add = |label, shortcut, action| {
            entries.push(Entry {
                label,
                shortcut,
                action,
            })
        };
        if writable {
            add(
                "File Conversion Studio · Convert to…",
                "Ctrl+Shift+M",
                Studio,
            );
            add(
                "FilePika Connect · Share, clipboard and QR code",
                "Ctrl+Shift+S",
                Share,
            );
            if count == 1
                && !tab.recursive
                && !tab.selected_entries()[0].folder
                && crate::conversion::kind(&tab.selected_paths()[0])
                    == Some(crate::conversion::Kind::Image)
            {
                add("FilePika Lens · Find similar photos", "", Lens);
                add("Detect objects & faces · Offline", "", Detect);
            }
            add("Git · Developer tools", "Ctrl+Shift+B", Developer);
            add("Open in VS Code", "", Editor(0));
            add("Open in Cursor", "", Editor(1));
            add("Open in Zed", "", Editor(2));
            add("Integrated terminal", "Ctrl+J", Console);
            add(
                "Photo & Media Manager · Gallery, timeline, similar images, EXIF and GPS map",
                "F3",
                Gallery,
            );
            add(
                "Local AI Assistant · Search, summarize, rename and categorize",
                "Ctrl+Shift+I",
                Assistant,
            );
            add(
                "Secure Vault · Create or unlock an encrypted folder",
                "Ctrl+Shift+U",
                Vault,
            );
            add("FilePika Shelf", "Ctrl+Shift+Space", Shelf);
            add("Clipboard history · Files", "", ClipboardHistory);
            if count > 0 {
                add("Add to Shelf", "", AddShelf)
            }
            if count == 1 && !tab.selected_entries()[0].folder {
                add(
                    if parts::manifest(&tab.selected_paths()[0]) {
                        "Merge parts · FilePika.fpsplit"
                    } else {
                        "Split file · Numbered parts"
                    },
                    "",
                    Parts,
                );
            }
            add("Duplicate file finder", "F8", Analyze(Mode::Duplicates));
            add("Disk usage analyzer", "F9", Analyze(Mode::Usage));
            add("Open terminal here", "Ctrl+`", Terminal(false));
            if count == 1 && self.terminal_folder(true, cx).is_some() {
                add("Open selected folder in terminal", "", Terminal(true));
            }
        }
        add(
            "Cloud storage · Google Drive / OneDrive / Dropbox / S3",
            "Ctrl+Shift+K",
            Cloud,
        );
        add("Network drives · FTP / SFTP / SMB", "Ctrl+K", Network);
        add(
            "Recovery Center · Recycle Bin, versions & automatic backup",
            "F11",
            Recovery,
        );
        add(
            "Storage Center · Drive health, live performance and disk benchmark",
            "Shift+F9",
            Storage,
        );
        add(
            "Smart Cleanup · Temporary files, caches and old downloads",
            "Shift+F8",
            Cleanup,
        );
        add("File history", "", Activity);
        add("Automation rules", "", Automation);
        add(
            "Workspaces · named tab groups · save and restore layouts",
            "F12",
            Layouts,
        );
        add("Transfer queue", "F10", Queue);
        if !crate::updater::packaged() {
            add("Check for updates", "", Updates);
        }
        add("Open settings", "Ctrl+,", Settings);
        add("Open folder…", "Ctrl+O", Choose);
        add("New tab", "Ctrl+T", NewTab);
        if b.tabs.len() > 1 {
            add("Close tab", "Ctrl+W", CloseTab);
        }
        if !b.closed.is_empty() {
            add("Reopen closed tab", "Ctrl+Shift+T", Reopen);
        }
        add("Toggle split panes", "F6", Split);
        add("Toggle four panes", "Shift+F6", Quad);
        add("Visual diff · Compare files", "Shift+F7", VisualDiff);
        if self.split {
            add("Compare and sync folders", "F7", Compare);
            add("Switch pane", "Tab", Switch);
        }
        add("Go to parent folder", "Alt+Up", Parent);
        add("Refresh folder", "F5", Refresh);
        add("Toggle search in subfolders", "Ctrl+F", Search);
        add(
            "Instant search across drives",
            "Ctrl+Shift+F",
            InstantSearch,
        );
        add("Full-text search & OCR", "", ContentSearch);
        if count > 0 {
            add("Quick Look", "Space", QuickLook);
        }
        add("Toggle grid / list view", "Ctrl+G", Grid);
        add("Toggle preview panel", "Alt+P", Preview);
        add("Toggle hidden files", "Ctrl+H", Hidden);
        add("Toggle light / dark theme", "Ctrl+Shift+L", Theme);
        if !tab.visible.is_empty() {
            add("Select all", "Ctrl+A", SelectAll);
        }
        if count <= 1 {
            add(
                "Show properties · SHA-256 checksum",
                "Alt+Enter",
                Properties,
            );
        }
        if count > 0 {
            add("Copy selection", "Ctrl+C", File(Command::Copy));
        }
        if writable {
            add("Plugins…", "", Plugins);
            add("New folder…", "Ctrl+Shift+N", File(Command::New));
            add("Paste here", "Ctrl+V", File(Command::Paste));
            add("Toggle bookmark", "Ctrl+D", Bookmark);
            add("Toggle favorites", "Ctrl+Shift+D", Favorite);
            if count > 0 {
                add("Cut selection", "Ctrl+X", File(Command::Cut));
                add("Move selection to trash…", "Delete", File(Command::Trash));
                let encrypted = count == 1
                    && !tab.selected_entries()[0].folder
                    && encryption::is_age(&tab.selected_entries()[0].path);
                add(
                    if encrypted {
                        "Decrypt age file…"
                    } else {
                        "Encrypt selection…"
                    },
                    "",
                    Encryption,
                );
                add("Compress to ZIP or 7z…", "", Archive("Compress…"));
            }
            if count > 1 {
                add("Bulk rename…", "F2", File(Command::Rename));
            }
            if count == 1 {
                add("Rename…", "F2", File(Command::Rename));
                let item = tab.selected_entries()[0];
                if !item.folder && archive::Format::detect(&item.path).is_some() {
                    add("Extract here", "", Archive("Extract here"));
                    add("Extract to folder…", "", Archive("Extract to…"));
                }
            }
        }
        if !self.ops.undo.is_empty() {
            add("Undo", "Ctrl+Z", History(false));
        }
        if !self.ops.redo.is_empty() {
            add("Redo", "Ctrl+Shift+Z", History(true));
        }
        entries
    }
    fn execute_entry(&mut self, action: PaletteAction, cx: &mut Context<Self>) {
        use PaletteAction::*;
        self.ops.palette = None;
        match action {
            Shelf => self.show_shelf(false, cx),
            ClipboardHistory => self.show_shelf(true, cx),
            AddShelf => self.add_selection(cx),
            Parts => self.open_parts(cx),
            Vault => self.open_vault(cx),
            Assistant => self.open_assistant(cx),
            Studio => self.open_studio(cx),
            Share => self.open_share(None, cx),
            Developer => self.open_developer(cx),
            Editor(index) => self.open_editor(index, cx),
            Plugins => self.open_plugins(cx),
            Encryption => self.open_encryption(cx),
            Recovery => self.open_recovery(false, cx),
            Storage => self.open_storage(cx),
            Cleanup => self.open_cleanup(cx),
            Lens => self.open_lens(cx),
            Detect => self.open_detector(cx),
            Gallery => self.open_gallery(cx),
            Activity => self.open_activity(cx),
            Automation => self.open_rules(cx),
            QuickLook => self.quick_open(cx),
            InstantSearch => self.open_instant(cx),
            ContentSearch => self.open_contents(cx),
            Terminal(selected) => self.open_terminal(selected, cx),
            Console => self.show_console(cx),
            Layouts => self.open_layouts(cx),
            Queue => self.open_queue(cx),
            Cloud => self.open_cloud(cx),
            Network => self.open_network(cx),
            Compare => self.compare_folders(cx),
            VisualDiff => self.compare_selected(cx),
            Analyze(mode) => self.analyze(mode, cx),
            Settings => self.open_preferences(cx),
            Updates => self.open_updates(cx),
            File(cmd) => self.command(cmd, cx),
            Properties => self.show_properties(cx),
            History(redo) => self.history(redo, cx),
            Archive(label) => self.archive_action(label, cx),
            _ => self.panes[self.active].update(cx, |b, cx| match action {
                Split => cx.emit(PaneEvent::Toggle),
                Quad => cx.emit(PaneEvent::Quad),
                Switch => cx.emit(PaneEvent::Switch),
                Theme => b.toggle_theme(cx),
                Grid => b.toggle_grid(cx),
                Preview => b.toggle_preview(cx),
                Hidden => {
                    b.current_mut().hidden = !b.current().hidden;
                    b.filter(cx)
                }
                Search => b.toggle_search(cx),
                Choose => b.choose(cx),
                Parent => b.up(cx),
                Refresh => b.load(cx),
                NewTab => b.new_tab(b.current().history.current().to_owned(), cx),
                CloseTab => b.close_tab(b.active, cx),
                Reopen => {
                    if let Some(path) = b.closed.pop() {
                        b.new_tab(path, cx)
                    }
                }
                SelectAll => {
                    b.current_mut().select_all();
                    cx.notify()
                }
                Favorite => b.toggle_favorites(cx),
                Bookmark => b.toggle_bookmark(cx),
                _ => unreachable!(),
            }),
        }
        cx.notify();
    }
    pub(super) fn palette_key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let k = &e.keystroke;
        let entries = self.entries(cx);
        let picker = self.ops.palette.as_mut().unwrap();
        let matches = picker.filter(entries);
        let n = matches.len().max(1);
        picker.index = picker.index.min(n - 1);
        match k.key.as_str() {
            "escape" => self.ops.palette = None,
            "enter" => {
                if !e.is_held
                    && let Some(item) = matches.get(picker.index)
                {
                    self.execute_entry(item.action, cx)
                }
            }
            "up" => picker.index = (picker.index + n - 1) % n,
            "down" => picker.index = (picker.index + 1) % n,
            "home" => picker.index = 0,
            "end" => picker.index = n - 1,
            "backspace" => {
                picker.query.pop();
                picker.index = 0
            }
            _ if k.modifiers.control || k.modifiers.platform => {
                if k.key == "v"
                    && let Some(text) = cx.read_from_clipboard().and_then(|c| c.text())
                {
                    picker
                        .query
                        .extend(text.chars().filter(|c| !c.is_control()).take(128));
                    picker.index = 0;
                }
            }
            _ => {
                if let Some(text) = &k.key_char
                    && !text.chars().any(char::is_control)
                {
                    picker.query.push_str(text);
                    picker.index = 0;
                }
            }
        }
        cx.notify()
    }
    pub(super) fn palette_card(&self, t: Palette, cx: &mut Context<Self>) -> Option<Div> {
        let picker = self.ops.palette.as_ref()?;
        let entries = picker.filter(self.entries(cx));
        let count = entries.len();
        let index = picker.index.min(count.saturating_sub(1));
        let start = index.saturating_sub(3).min(count.saturating_sub(7));
        let mut results = div()
            .p_2()
            .flex()
            .flex_col()
            .h(px(268.))
            .on_scroll(cx.listener(move |s, e: &ScrollEvent, _, cx| {
                let y = e.delta.pixel_delta(px(36.)).y;
                if let Some(p) = &mut s.ops.palette {
                    p.index = if y > px(0.) {
                        index.saturating_sub(1)
                    } else {
                        (index + 1).min(count.saturating_sub(1))
                    };
                    cx.notify();
                }
                cx.stop_propagation();
            }));
        if count == 0 {
            results = results.child(
                div()
                    .debug_selector(|| "no-commands".into())
                    .p_4()
                    .text_color(rgb(t.muted))
                    .child("No matching commands"),
            );
        }
        for (i, entry) in entries.into_iter().enumerate().skip(start).take(7) {
            let selected = i == index;
            results = results.child(
                div()
                    .id(("command", i))
                    .debug_selector(move || format!("command-{}", entry.label))
                    .h(px(36.))
                    .rounded_md()
                    .flex()
                    .items_center()
                    .px_3()
                    .cursor_pointer()
                    .when(selected, |el| {
                        el.bg(rgb(t.active)).text_color(rgb(t.accent))
                    })
                    .when(!selected, |el| el.hover(|el| el.bg(rgb(t.hover))))
                    .child(div().flex_1().child(entry.label))
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(t.muted))
                            .child(entry.shortcut),
                    )
                    .on_click(cx.listener(move |s, _, _, cx| s.execute_entry(entry.action, cx))),
            );
        }
        let empty = picker.query.is_empty();
        let card = div()
            .w(px(550.))
            .bg(rgb(t.canvas))
            .border_1()
            .border_color(rgb(t.line))
            .rounded_xl()
            .shadow_lg()
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_4()
                    .h(px(52.))
                    .bg(rgb(t.surface))
                    .child(div().text_lg().text_color(rgb(t.accent)).child(">"))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .when(empty, |el| el.text_color(rgb(t.muted)))
                            .child(if empty {
                                "Search commands…".to_owned()
                            } else {
                                picker.query.clone()
                            }),
                    )
                    .child(button("dismiss-palette", "Esc", t).on_click(cx.listener(
                        |s, _, _, cx| {
                            s.ops.palette = None;
                            cx.notify()
                        },
                    ))),
            )
            .child(results)
            .child(
                div()
                    .flex()
                    .justify_between()
                    .px_4()
                    .py_2()
                    .text_xs()
                    .text_color(rgb(t.muted))
                    .border_t_1()
                    .border_color(rgb(t.line))
                    .child("↑ ↓  Navigate     Enter  Run     Esc  Close")
                    .child(format!("{} / {count}", (index + 1).min(count))),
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
    use gpui::{Modifiers, MouseButton, TestAppContext};
    #[gpui::test]
    fn palette_filters_and_dispatches(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(tmp.path().to_owned(), w, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("ctrl-shift-p g r i d enter");
        cx.run_until_parked();
        ws.read_with(cx, |s, cx| {
            let tab = s.panes[0].read(cx).current();
            assert!(tab.grid);
            assert!(tab.query.is_empty());
            assert!(s.ops.palette.is_none());
        });
        let pos = cx.debug_bounds("commands").unwrap().center();
        cx.simulate_click(pos, Modifiers::none());
        cx.simulate_keystrokes("end home down");
        ws.read_with(cx, |s, _| {
            assert_eq!(s.ops.palette.as_ref().unwrap().index, 1)
        });
        cx.simulate_keystrokes("q q q enter");
        cx.run_until_parked();
        assert!(cx.debug_bounds("no-commands").is_some());
        cx.simulate_keystrokes("escape ctrl-shift-p s e t t");
        cx.run_until_parked();
        let pos = cx.debug_bounds("command-Open settings").unwrap().center();
        cx.simulate_click(pos, Modifiers::none());
        cx.run_until_parked();
        assert!(cx.debug_bounds("settings-done").is_some());
        cx.simulate_keystrokes("escape ctrl-shift-p n e w space f enter");
        cx.run_until_parked();
        ws.read_with(cx, |s, _| assert!(s.ops.prompt.is_some()));
        cx.simulate_keystrokes("escape");
    }
    #[gpui::test]
    fn terminal_targets_context_folder_and_active_pane(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let child = root.join("sub dir");
        std::fs::create_dir(&child).unwrap();
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(root.to_owned(), w, cx));
        cx.run_until_parked();
        let row = cx.debug_bounds("row-0").unwrap().center();
        cx.simulate_mouse_down(row, MouseButton::Right, Modifiers::none());
        cx.simulate_mouse_up(row, MouseButton::Right, Modifiers::none());
        cx.run_until_parked();
        assert!(cx.debug_bounds("menu-Open in Terminal").is_some());
        ws.read_with(cx, |s, cx| {
            assert_eq!(s.terminal_folder(true, cx).unwrap(), child);
            assert_eq!(s.terminal_folder(false, cx).unwrap(), root);
        });
        cx.simulate_keystrokes("escape alt-shift-enter");
        cx.run_until_parked();
        ws.read_with(cx, |s, cx| {
            assert_eq!(s.terminal_folder(false, cx).unwrap(), child)
        });
        cx.simulate_keystrokes("tab");
        cx.run_until_parked();
        ws.read_with(cx, |s, cx| {
            assert_eq!(s.terminal_folder(false, cx).unwrap(), root)
        });
    }
}
