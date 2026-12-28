use super::*;
use filepika_core::operations::conflict::{Choice, Conflict};
use std::io;

pub(super) struct Dialog {
    conflict: Conflict,
    all: bool,
    reply: async_channel::Sender<(Choice, bool)>,
}

pub(super) async fn execute(
    jobs: &mut [Step],
    control: &Control,
    recovery_enabled: bool,
    prompts: Option<async_channel::Sender<Dialog>>,
    done: &mut Vec<usize>,
    inverse: &mut Batch,
    skipped: &mut usize,
) -> io::Result<()> {
    Step::preflight_renames(jobs, control)?;
    let mut policy = None;
    for (index, step) in jobs.iter_mut().enumerate() {
        let cancelled = || io::Error::new(io::ErrorKind::Interrupted, "Cancelled");
        if control.cancelled() {
            return Err(cancelled());
        }
        if let Some(prompts) = &prompts
            && let Some(conflict) = step.conflict()?
        {
            let choice = match policy {
                Some((choice, folder))
                    if choice != Choice::Replace
                        || (conflict.replace_allowed && conflict.target_folder == folder) =>
                {
                    choice
                }
                _ => {
                    let (reply, answer) = async_channel::bounded(1);
                    prompts
                        .send(Dialog {
                            conflict: conflict.clone(),
                            all: false,
                            reply,
                        })
                        .await
                        .map_err(|_| cancelled())?;
                    let (choice, all) = answer.recv().await.map_err(|_| cancelled())?;
                    if all {
                        policy = Some((choice, conflict.target_folder));
                    }
                    choice
                }
            };
            if !step.resolve(&conflict, choice, control)? {
                *skipped += 1;
                continue;
            }
            if recovery_enabled && choice == Choice::Replace {
                crate::recovery::before_replace(&conflict.target)?;
                if control.cancelled() {
                    return Err(cancelled());
                }
            }
        }
        #[cfg(target_os = "macos")]
        let origin = match step.operation() {
            Operation::Trash(path) if recovery_enabled => {
                std::fs::symlink_metadata(path).ok().map(|m| (path, m))
            }
            _ => None,
        };
        if let Some(reverse) = step.run(index + 1, control)? {
            inverse.push(reverse);
        }
        #[cfg(target_os = "macos")]
        if let Some((path, meta)) = origin {
            let _ = crate::recovery::bin::remember(path, &meta);
        }
        done.push(index);
    }
    Ok(())
}

fn kind(folder: bool, size: u64) -> String {
    if folder {
        "Folder".into()
    } else {
        format!("File · {}", view::bytes(size))
    }
}

impl Workspace {
    fn decide(&mut self, choice: Option<Choice>, cx: &mut Context<Self>) {
        if let Some(dialog) = self.ops.conflict.take() {
            if let Some(choice) = choice {
                let _ = dialog.reply.try_send((choice, dialog.all));
            }
            cx.notify();
        }
    }

    pub(super) fn conflict_keys(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) {
        cx.stop_propagation();
        if !e.is_held && e.keystroke.key == "escape" {
            self.decide(None, cx);
        }
    }

    pub(super) fn conflict_card(&self, t: Palette, cx: &mut Context<Self>) -> Option<Div> {
        let d = self.ops.conflict.as_ref()?;
        let c = &d.conflict;
        let mut card = div()
            .flex()
            .flex_col()
            .gap_3()
            .p_5()
            .w(px(620.))
            .bg(rgb(t.canvas))
            .border_1()
            .border_color(rgb(t.line))
            .shadow_lg()
            .rounded_xl()
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::BOLD)
                    .child("Name already in use"),
            )
            .child(
                div()
                    .text_color(rgb(t.accent))
                    .truncate()
                    .child(c.target.file_name()?.to_string_lossy().into_owned()),
            );
        for (label, path, detail) in [
            ("Incoming", &c.source, kind(c.source_folder, c.source_bytes)),
            ("Existing", &c.target, kind(c.target_folder, c.target_bytes)),
        ] {
            card = card.child(
                div()
                    .flex()
                    .flex_col()
                    .bg(rgb(t.surface))
                    .rounded_md()
                    .p_2()
                    .child(div().flex().justify_between().child(label).child(detail))
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(t.muted))
                            .truncate()
                            .child(path.display().to_string()),
                    ),
            );
        }
        let warning = if !c.replace_allowed {
            "Replace is unavailable for overlapping paths or different item types."
        } else if c.target_folder {
            "Replace sends the entire existing folder to Trash. Folders will not be merged."
        } else {
            "Replace sends the existing file to Trash. Restore it from Trash if needed."
        };
        card = card
            .child(div().text_sm().text_color(rgb(t.muted)).child(warning))
            .child(
                div()
                    .id("conflict-all")
                    .debug_selector(|| "conflict-all".into())
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .child(
                        div()
                            .size(px(18.))
                            .rounded_sm()
                            .border_1()
                            .border_color(rgb(t.accent))
                            .bg(rgb(if d.all { t.accent } else { t.surface }))
                            .text_color(rgb(t.canvas))
                            .flex()
                            .justify_center()
                            .items_center()
                            .child(if d.all { "✓" } else { "" }),
                    )
                    .child("Apply to all similar conflicts in this batch")
                    .on_click(cx.listener(|s, _, _, cx| {
                        if let Some(d) = &mut s.ops.conflict {
                            d.all = !d.all;
                            cx.notify();
                        }
                    })),
            );
        let mut actions = div().flex().justify_end().gap_2();
        for (id, label, choice) in [
            ("conflict-cancel", "Cancel batch", None),
            ("conflict-skip", "Skip", Some(Choice::Skip)),
            ("conflict-both", "Keep Both", Some(Choice::KeepBoth)),
            ("conflict-replace", "Replace", Some(Choice::Replace)),
        ] {
            let replace = choice == Some(Choice::Replace);
            let enabled = !replace || c.replace_allowed;
            actions = actions.child(
                button(id, label, t)
                    .when(replace, |el| el.text_color(rgb(t.error)))
                    .when(choice == Some(Choice::KeepBoth), |el| {
                        el.bg(rgb(t.active)).text_color(rgb(t.accent))
                    })
                    .when(!enabled, |el| el.opacity(0.4).cursor_default())
                    .when(enabled, |el| {
                        el.on_click(cx.listener(move |s, _, _, cx| s.decide(choice, cx)))
                    }),
            );
        }
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .bg(rgba(0x00000088))
                .flex()
                .items_center()
                .justify_center()
                .child(card.child(actions)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Transfer, Workspace};
    use gpui::{Modifiers, TestAppContext};
    use std::fs;

    #[gpui::test]
    fn apply_all_skips_only_conflicts_and_resets_at_next_batch(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let dest = root.join("dest");
        fs::create_dir(&dest).unwrap();
        for name in ["a", "b", "c", "d"] {
            fs::write(root.join(name), "incoming").unwrap();
        }
        for name in ["a", "c", "d"] {
            fs::write(dest.join(name), "old").unwrap();
        }
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(root.to_owned(), w, cx));
        cx.run_until_parked();
        ws.update(cx, |s, cx| {
            let paths = vec![root.join("a"), root.join("b"), root.join("c")];
            s.ops.clipboard = Some((paths.clone(), Transfer::Cut));
            s.transfer(paths, dest.clone(), Transfer::Cut, true, cx);
            s.transfer(
                vec![root.join("d")],
                dest.clone(),
                Transfer::Copy,
                false,
                cx,
            );
        });
        cx.run_until_parked();
        for id in ["conflict-all", "conflict-skip"] {
            let pos = cx.debug_bounds(id).unwrap().center();
            cx.simulate_click(pos, Modifiers::none());
            cx.run_until_parked();
        }
        ws.read_with(cx, |s, _| {
            assert_eq!(
                s.ops.clipboard.as_ref().unwrap().0,
                [root.join("a"), root.join("c")]
            );
            let d = s.ops.conflict.as_ref().unwrap();
            assert_eq!(d.conflict.source, root.join("d"));
            assert!(!d.all);
        });
        let pos = cx.debug_bounds("conflict-both").unwrap().center();
        cx.simulate_click(pos, Modifiers::none());
        cx.run_until_parked();
        assert!(!root.join("b").exists());
        assert_eq!(fs::read(dest.join("b")).unwrap(), b"incoming");
        assert_eq!(fs::read(dest.join("d (2)")).unwrap(), b"incoming");
        for name in ["a", "c", "d"] {
            assert_eq!(fs::read(dest.join(name)).unwrap(), b"old");
        }
        ws.read_with(cx, |s, _| assert_eq!(s.ops.undo.len(), 2));
    }

    #[gpui::test]
    fn keep_both_for_all_moves_undoes_as_one_batch(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let dest = root.join("dest");
        fs::create_dir(&dest).unwrap();
        for name in ["a.txt", "b.txt"] {
            fs::write(root.join(name), "incoming").unwrap();
            fs::write(dest.join(name), "old").unwrap();
        }
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(root.to_owned(), w, cx));
        cx.run_until_parked();
        ws.update(cx, |s, cx| {
            s.transfer(
                vec![root.join("a.txt"), root.join("b.txt")],
                dest.clone(),
                Transfer::Cut,
                false,
                cx,
            )
        });
        cx.run_until_parked();
        for id in ["conflict-all", "conflict-both"] {
            let pos = cx.debug_bounds(id).unwrap().center();
            cx.simulate_click(pos, Modifiers::none());
            cx.run_until_parked();
        }
        assert!(dest.join("a (2).txt").exists() && dest.join("b (2).txt").exists());
        cx.simulate_keystrokes("ctrl-z");
        cx.run_until_parked();
        assert!(root.join("a.txt").exists() && root.join("b.txt").exists());
        assert_eq!(fs::read_dir(&dest).unwrap().count(), 2);
    }
}
