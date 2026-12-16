use super::*;
use filepika_core::operations::{Operation, Transfer};
use theme::Palette;

#[derive(Default)]
pub(super) struct Operations {
    clipboard: Option<(PathBuf, Transfer)>,
    prompt: Option<Prompt>,
    running: bool,
    status: String,
    failed: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Command {
    New,
    Copy,
    Cut,
    Paste,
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
            Self::Rename => "Rename",
            Self::Trash => "Trash",
        }
    }
}

struct Prompt {
    command: Command,
    path: PathBuf,
    text: String,
    // Byte offsets always lie on UTF-8 boundaries.
    selection: std::ops::Range<usize>,
}
impl Prompt {
    fn replace(&mut self, value: &str) {
        let end = self.selection.start + value.len();
        self.text.replace_range(self.selection.clone(), value);
        self.selection = end..end;
    }
    fn edit(&mut self, k: &Keystroke, cx: &App) {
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
    fn selected_path(&self, cx: &App) -> Option<PathBuf> {
        let t = self.panes[self.active].read(cx).current();
        Some(t.listing.entries[*t.visible.get(t.selected?)?].path.clone())
    }

    pub(super) fn operation_keys(
        &mut self,
        e: &KeyDownEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let k = &e.keystroke;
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
        if k.modifiers.alt {
            return;
        }
        let cmd = match (k.modifiers.control || k.modifiers.platform, k.key.as_str()) {
            (true, "c") => Command::Copy,
            (true, "x") => Command::Cut,
            (true, "v") => Command::Paste,
            (true, "n") if k.modifiers.shift => Command::New,
            (false, "delete") => Command::Trash,
            (false, "f2") => Command::Rename,
            (false, "escape")
                if self.ops.clipboard.is_some()
                    && self.panes[self.active].read(cx).current().query.is_empty() =>
            {
                self.ops.clipboard = None;
                self.ops.status.clear();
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
        if self.ops.running || self.ops.prompt.is_some() {
            return;
        }
        self.ops.failed = false;
        self.ops.status.clear();
        cx.notify();
        let tab = self.panes[self.active].read(cx).current();
        let parent = tab.history.current().to_owned();
        if cmd == Command::Paste {
            if let Some((source, mode)) = self.ops.clipboard.clone() {
                self.start(
                    Operation::Paste {
                        source,
                        parent,
                        mode,
                    },
                    cx,
                );
            } else {
                self.ops.status = "Copy or cut an item in FilePika first".into();
            }
            return;
        }
        if cmd == Command::New {
            self.ops.prompt = Some(Prompt {
                command: cmd,
                path: parent,
                text: "New folder".into(),
                selection: 0..10,
            });
            return;
        }
        let Some(path) = self.selected_path(cx) else {
            self.ops.status = "Select an item first".into();
            return;
        };
        match cmd {
            Command::Copy | Command::Cut => {
                let mode = if cmd == Command::Copy {
                    Transfer::Copy
                } else {
                    Transfer::Cut
                };
                self.ops.clipboard = Some((path, mode));
            }
            Command::Rename | Command::Trash => {
                let text = path.file_name().unwrap().to_string_lossy().into_owned();
                let end = if tab.listing.entries[tab.visible[tab.selected.unwrap()]].folder {
                    text.len()
                } else {
                    path.file_stem()
                        .map_or(text.len(), |s| s.to_string_lossy().len().min(text.len()))
                };
                self.ops.prompt = Some(Prompt {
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
            Command::Trash => Operation::Trash(p.path),
            _ => unreachable!(),
        };
        self.start(operation, cx)
    }

    fn start(&mut self, op: Operation, cx: &mut Context<Self>) {
        self.ops.running = true;
        self.ops.status = match &op {
            Operation::Create { .. } => "Creating folder…",
            Operation::Rename { .. } => "Renaming…",
            Operation::Trash(_) => "Moving to Trash…",
            Operation::Paste {
                mode: Transfer::Cut,
                ..
            } => "Moving…",
            Operation::Paste { .. } => "Copying…",
        }
        .into();
        cx.notify();
        let task = cx.background_spawn(async move {
            let result = op.execute();
            (op, result)
        });
        cx.spawn(async move |this, cx| {
            let (operation, result) = task.await;
            let _ = this.update(cx, |s, cx| {
                s.ops.running = false;
                match result {
                    Ok(()) => s.finished(operation, cx),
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
                    }
                }
                cx.notify()
            });
        })
        .detach();
    }

    fn finished(&mut self, op: Operation, cx: &mut Context<Self>) {
        let mut moved = None;
        let mut removed = None;
        let mut changed = Vec::new();
        self.ops.status = match op {
            Operation::Create { parent, .. } => {
                changed.push(parent);
                "Folder created"
            }
            Operation::Rename { source, name } => {
                let dest = source.with_file_name(name);
                moved = Some((source, dest));
                "Renamed"
            }
            Operation::Trash(path) => {
                removed = Some(path);
                "Moved to Trash"
            }
            Operation::Paste {
                source,
                parent,
                mode,
            } => {
                if mode == Transfer::Cut {
                    let dest = parent.join(source.file_name().unwrap());
                    moved = Some((source, dest));
                    self.ops.clipboard = None;
                    "Moved"
                } else {
                    changed.push(parent);
                    "Copied"
                }
            }
        }
        .into();
        if let Some((from, to)) = &moved {
            changed.push(from.parent().unwrap().to_owned());
            changed.push(to.parent().unwrap().to_owned());
            if let Some((path, _)) = &mut self.ops.clipboard
                && let Ok(rest) = path.strip_prefix(from)
            {
                *path = if rest.as_os_str().is_empty() {
                    to.clone()
                } else {
                    to.join(rest)
                };
            }
        }
        if let Some(path) = &removed {
            changed.push(path.parent().unwrap().to_owned());
            if self
                .ops
                .clipboard
                .as_ref()
                .is_some_and(|(p, _)| p.starts_with(path))
            {
                self.ops.clipboard = None
            }
        }
        for pane in &self.panes {
            pane.update(cx, |b, cx| {
                for i in 0..b.tabs.len() {
                    let tab = &mut b.tabs[i];
                    let old = tab.history.current().to_owned();
                    if let Some((from, to)) = &moved {
                        tab.history.relocate(from, to)
                    }
                    if let Some(path) = &removed
                        && old.starts_with(path)
                    {
                        tab.history.visit(path.parent().unwrap().to_owned());
                    }
                    if changed.contains(&old) || old != tab.history.current() {
                        b.load_at(i, cx)
                    }
                }
            });
        }
    }
}

fn button(id: &'static str, label: &'static str, t: Palette) -> Stateful<Div> {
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
    pub(super) fn command_bar(&self, t: Palette, cx: &mut Context<Self>) -> Div {
        let selected = self.selected_path(cx).is_some();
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
        for cmd in [
            Command::New,
            Command::Copy,
            Command::Cut,
            Command::Paste,
            Command::Rename,
            Command::Trash,
        ] {
            let enabled = !self.ops.running
                && match cmd {
                    Command::New => true,
                    Command::Paste => self.ops.clipboard.is_some(),
                    _ => selected,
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
        let mut status = self.ops.status.clone();
        if !self.ops.running
            && !self.ops.failed
            && let Some((path, mode)) = &self.ops.clipboard
        {
            if !status.is_empty() {
                status.push_str("  ·  ")
            }
            status.push_str(&format!(
                "{mode:?}  {}",
                path.file_name().unwrap().to_string_lossy()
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
                .child("The selected item and any contents will move to the system Trash.");
        } else {
            let range = p.selection.clone();
            card = card
                .child(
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
                        .child(div().flex_shrink_0().child(p.text[range.end..].to_owned())),
                )
                .child(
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
    use gpui::{Modifiers, TestAppContext};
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
        cx.simulate_keystrokes("down alt-enter tab down ctrl-c tab ctrl-v");
        cx.run_until_parked();
        assert_eq!(fs::read_to_string(dir.join("a.txt")).unwrap(), "hello");
        assert!(tmp.path().join("a.txt").exists());
        cx.simulate_keystrokes("ctrl-v");
        cx.run_until_parked();
        assert!(ws.read_with(cx, |s, _| s.ops.failed));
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
