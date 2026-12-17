use super::*;
use std::io;

#[derive(Clone, Copy, PartialEq)]
enum Action {
    Compress,
    Browse,
    Here,
    To,
}
impl Action {
    fn label(self) -> &'static str {
        match self {
            Self::Compress => "Compress",
            Self::Browse => "Browse archive",
            Self::Here => "Extract here",
            Self::To => "Extract to folder",
        }
    }
}
pub(super) struct Dialog {
    action: Action,
    paths: Vec<PathBuf>,
    parent: PathBuf,
    name: Option<Prompt>,
    password: Prompt,
    editing_password: bool,
}

fn field(text: String) -> Prompt {
    Prompt {
        command: Command::New,
        path: PathBuf::new(),
        trash_paths: vec![],
        selection: 0..text.len(),
        text,
    }
}

impl Dialog {
    fn run(self, c: &Control) -> io::Result<Option<tempfile::TempDir>> {
        let source = &self.paths[0];
        let name = self.name.as_ref().map(|f| f.text.as_str());
        let pwd = &self.password.text;
        match self.action {
            Action::Browse => return archive::browse(source, pwd, c).map(Some),
            Action::Compress => {
                archive::create(&self.paths, &self.parent, name.unwrap(), pwd, c)?;
            }
            Action::Here | Action::To => {
                archive::extract(source, &self.parent, name, pwd, c)?;
            }
        }
        Ok(None)
    }
}

impl Workspace {
    pub(in crate::panes) fn browse_archive(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.prepare_archive(Action::Browse, vec![path], cx)
    }
    pub(super) fn archive_action(&mut self, label: &str, cx: &mut Context<Self>) {
        let action = match label {
            "Compress…" => Action::Compress,
            "Extract here" => Action::Here,
            _ => Action::To,
        };
        let paths = self.panes[self.active].read(cx).current().selected_paths();
        self.prepare_archive(action, paths, cx);
    }
    fn prepare_archive(&mut self, action: Action, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if self.ops.running.is_some() || paths.is_empty() {
            return;
        }
        let source = &paths[0];
        let parent = if action == Action::Compress {
            self.panes[self.active]
                .read(cx)
                .current()
                .history
                .current()
                .to_owned()
        } else {
            source.parent().unwrap().to_owned()
        };
        if archive_source(&parent, cx).is_some() {
            return;
        }
        let stem = source.file_stem().unwrap_or_default().to_string_lossy();
        let name = match action {
            Action::Compress => Some(field(if paths.len() == 1 {
                format!("{stem}.zip")
            } else {
                "Archive.zip".into()
            })),
            Action::To => Some(field(
                if stem.to_lowercase().ends_with(".tar")
                    && archive::Format::detect(source) == Some(archive::Format::TarGz)
                {
                    stem[..stem.len() - 4].into()
                } else {
                    stem.into_owned()
                },
            )),
            _ => None,
        };
        self.ops.archive = Some(Dialog {
            action,
            paths,
            parent,
            editing_password: name.is_none(),
            name,
            password: field(String::new()),
        });
        cx.notify();
    }
    pub(super) fn archive_keys(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let d = self.ops.archive.as_mut().unwrap();
        match e.keystroke.key.as_str() {
            "escape" => self.ops.archive = None,
            "enter" if !e.is_held => self.run_archive(cx),
            "tab" if d.name.is_some() => d.editing_password = !d.editing_password,
            _ if d.editing_password => d.password.edit(&e.keystroke, cx),
            _ => d.name.as_mut().unwrap().edit(&e.keystroke, cx),
        }
        cx.notify()
    }

    fn run_archive(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.ops.archive.take() else {
            return;
        };
        let source = d.paths[0].clone();
        let origin = self.active;
        let action = d.action;
        let control = Arc::new(Control::default());
        self.ops.running = Some(Active {
            control: control.clone(),
            total: 1,
        });
        self.ops.status = action.label().into();
        self.ops.failed = false;
        Self::poll_progress(&control, cx);
        cx.notify();
        let task = cx.background_spawn(async move { d.run(&control) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |s, cx| {
                let cancelled = s.ops.running.take().unwrap().control.cancelled();
                match result {
                    Ok(Some(temp)) => {
                        let root = temp.path().to_owned();
                        // Keep copied paths alive for the clipboard and drag sessions.
                        if cx.try_global::<ArchiveViews>().is_none() {
                            cx.set_global(ArchiveViews::default());
                        }
                        cx.global_mut::<ArchiveViews>().0.push((temp, source));
                        s.panes[origin].update(cx, |b, cx| b.new_tab(root, cx));
                        s.ops.status = "Archive opened".into();
                    }
                    result => {
                        s.ops.status = match result {
                            Ok(_) => {
                                s.ops.redo.clear();
                                if action == Action::Compress {
                                    "Archive created"
                                } else {
                                    "Archive extracted"
                                }
                                .into()
                            }
                            Err(_) if cancelled => "Cancelled".into(),
                            Err(err) => {
                                s.ops.failed = true;
                                format!("{} failed: {err}", action.label())
                            }
                        };
                        if action != Action::Browse {
                            for pane in &s.panes {
                                pane.update(cx, |b, cx| {
                                    for i in 0..b.tabs.len() {
                                        b.load_at(i, cx);
                                    }
                                });
                            }
                        }
                    }
                }
                cx.notify()
            });
        })
        .detach();
    }
    pub(super) fn archive_dialog(&self, t: Palette, cx: &mut Context<Self>) -> Option<Div> {
        let d = self.ops.archive.as_ref()?;
        let mut card = div()
            .flex()
            .flex_col()
            .gap_3()
            .w(px(470.))
            .p_5()
            .bg(rgb(t.canvas))
            .border_1()
            .border_color(rgb(t.line))
            .shadow_lg()
            .rounded_xl()
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::BOLD)
                    .child(d.action.label()),
            )
            .child(div().text_sm().text_color(rgb(t.muted)).truncate().child(
                if d.action == Action::Compress {
                    format!("{} selected  ·  {}", d.paths.len(), d.parent.display())
                } else {
                    d.paths[0].display().to_string()
                },
            ));
        for password in [false, true] {
            let input = if password {
                &d.password
            } else if let Some(name) = &d.name {
                name
            } else {
                continue;
            };
            let focused = password == d.editing_password;
            let label = if password {
                "Password (optional)"
            } else if d.action == Action::Compress {
                "Archive name (.zip or .7z)"
            } else {
                "New folder next to archive"
            };
            let range = input.selection.clone();
            let display = |text: &str| {
                if password {
                    "•".repeat(text.chars().count())
                } else {
                    text.to_owned()
                }
            };
            card = card.child(div().text_sm().child(label)).child(
                div()
                    .id(if password {
                        "archive-password"
                    } else {
                        "archive-name"
                    })
                    .h(px(38.))
                    .flex()
                    .items_center()
                    .px_2()
                    .rounded_md()
                    .bg(rgb(t.surface))
                    .border_1()
                    .border_color(rgb(if focused { t.accent } else { t.line }))
                    .overflow_hidden()
                    .child(
                        div()
                            .flex_shrink_0()
                            .child(display(&input.text[..range.start])),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .when(focused, |el| {
                                el.bg(rgb(t.accent))
                                    .text_color(rgb(t.canvas))
                                    .when(range.is_empty(), |el| el.w(px(2.)).h(px(20.)))
                            })
                            .child(display(&input.text[range.clone()])),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .child(display(&input.text[range.end..])),
                    )
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if let Some(d) = &mut s.ops.archive {
                            d.editing_password = password;
                            cx.notify()
                        }
                    })),
            );
        }
        card = card
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(t.muted))
                    .child(match d.action {
                        Action::Browse => {
                            "Opens a temporary read-only copy (up to 2 GiB). Press Enter to browse."
                        }
                        Action::Compress => "Tab to set a password. ZIP keeps file names visible.",
                        _ => "Existing files are never replaced. Extraction limit: 16 GiB.",
                    }),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(button("archive-cancel", "Cancel", t).on_click(cx.listener(
                        |s, _, _, cx| {
                            s.ops.archive = None;
                            cx.notify()
                        },
                    )))
                    .child(
                        button("archive-ok", d.action.label(), t)
                            .on_click(cx.listener(|s, _, _, cx| s.run_archive(cx))),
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
    use super::{Action, Workspace, archive_source};
    use gpui::{Modifiers, MouseButton, TestAppContext};
    #[gpui::test]
    fn compress_browse_and_extract(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        std::fs::write(root.join("sample.txt"), "hello").unwrap();
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(root.to_owned(), w, cx));
        cx.run_until_parked();
        let pos = cx.debug_bounds("row-0").unwrap().center();
        cx.simulate_click(pos, Modifiers::none());
        cx.simulate_mouse_down(pos, MouseButton::Right, Modifiers::none());
        cx.simulate_mouse_up(pos, MouseButton::Right, Modifiers::none());
        cx.run_until_parked();
        let action = cx.debug_bounds("menu-Compress…").unwrap().center();
        cx.simulate_click(action, Modifiers::none());
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        let zip = root.join("sample.zip");
        assert!(zip.is_file());
        ws.update(cx, |s, cx| s.browse_archive(zip.clone(), cx));
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        ws.read_with(cx, |s, cx| {
            let tab = s.panes[0].read(cx).current();
            assert_eq!(
                archive_source(tab.history.current(), cx),
                Some(zip.as_path())
            );
            assert_eq!(tab.visible.len(), 1);
        });
        cx.simulate_keystrokes("ctrl-shift-n");
        ws.read_with(cx, |s, _| assert!(s.ops.prompt.is_none()));
        ws.update(cx, |s, cx| s.prepare_archive(Action::To, vec![zip], cx));
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        assert_eq!(
            std::fs::read(root.join("sample/sample.txt")).unwrap(),
            b"hello"
        );
    }
}
