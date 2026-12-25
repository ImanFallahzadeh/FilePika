use super::*;
use filepika_core::operations::sync::{Comparison, Difference, compare};

pub(super) struct Dialog {
    roots: [PathBuf; 2],
    control: Arc<Control>,
    result: Option<Result<Comparison, String>>,
}

impl Workspace {
    pub(super) fn close_comparison(&mut self, cx: &mut Context<Self>) {
        if let Some(dialog) = self.ops.comparison.take() {
            dialog.control.cancel();
        }
        cx.notify();
    }

    pub(super) fn compare_folders(&mut self, cx: &mut Context<Self>) {
        if !self.split || self.ops.running.is_some() {
            return;
        }
        self.close_comparison(cx);
        let roots = [0, 1].map(|i| {
            self.panes[i]
                .read(cx)
                .current()
                .history
                .current()
                .to_owned()
        });
        let control = Arc::new(Control::default());
        let archive = roots.iter().any(|p| archive_source(p, cx).is_some());
        self.ops.comparison = Some(Dialog {
            roots: roots.clone(),
            control: control.clone(),
            result: archive.then(|| Err("Choose two local folders outside archives.".into())),
        });
        if archive {
            return;
        }
        let worker = control.clone();
        let task = cx.background_spawn(async move {
            compare(&roots[0], &roots[1], &worker).map_err(|e| e.to_string())
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |s, cx| {
                if let Some(d) = &mut s.ops.comparison
                    && Arc::ptr_eq(&d.control, &control)
                {
                    d.result = Some(result);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn sync_missing(&mut self, right: Option<bool>, cx: &mut Context<Self>) {
        if self.ops.running.is_some() {
            return;
        }
        let Some(Ok(diff)) = self.ops.comparison.as_mut().and_then(|d| d.result.as_mut()) else {
            return;
        };
        let mut jobs = Vec::new();
        if right != Some(false) {
            jobs.append(&mut diff.to_right);
        }
        if right != Some(true) {
            jobs.append(&mut diff.to_left);
        }
        if jobs.is_empty() {
            return;
        }
        self.close_comparison(cx);
        self.run(jobs, false, Direction::Forward, "Sync · ", cx);
    }

    pub(super) fn comparison_card(&self, t: Palette, cx: &mut Context<Self>) -> Option<Div> {
        let d = self.ops.comparison.as_ref()?;
        let mut card = div()
            .flex()
            .flex_col()
            .gap_2()
            .w(px(640.))
            .p_4()
            .bg(rgb(t.canvas))
            .shadow_lg()
            .border_1()
            .border_color(rgb(t.line))
            .rounded_xl()
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::BOLD)
                    .child("Compare folders"),
            )
            .children(
                ["Left", "Right"]
                    .into_iter()
                    .zip(&d.roots)
                    .map(|(side, p)| {
                        div()
                            .text_xs()
                            .truncate()
                            .text_color(rgb(t.muted))
                            .child(format!("{side}   {}", p.display()))
                    }),
            );
        let mut actions = div()
            .flex()
            .text_sm()
            .flex_wrap()
            .gap_1()
            .justify_end()
            .child(
                button(
                    "close-compare",
                    if d.result.is_some() {
                        "Close"
                    } else {
                        "Cancel"
                    },
                    t,
                )
                .on_click(cx.listener(|s, _, _, cx| s.close_comparison(cx))),
            );
        if d.result.is_some() {
            actions = actions.child(
                button("rescan", "Rescan", t)
                    .on_click(cx.listener(|s, _, _, cx| s.compare_folders(cx))),
            );
        }
        match &d.result {
            None => card = card.child("Comparing contents, including hidden files…"),
            Some(Err(error)) => {
                card = card.child(div().text_color(rgb(t.error)).child(error.clone()))
            }
            Some(Ok(diff)) => {
                let left = diff.to_right.len();
                let right = diff.to_left.len();
                let conflicts = diff.rows.len() - left - right;
                let summary = format!(
                    "{left} left only    ·    {right} right only    ·    {conflicts} conflicts    ·    {} identical files",
                    diff.identical
                );
                card = card.child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(summary),
                );
                if diff.rows.is_empty() {
                    card = card.child("Folder contents match.");
                } else {
                    let rows = cx.processor(move |s, range: std::ops::Range<usize>, _, _| {
                        let Some(Ok(diff)) =
                            s.ops.comparison.as_ref().and_then(|d| d.result.as_ref())
                        else {
                            return vec![];
                        };
                        range
                            .filter_map(|i| diff.rows.get(i))
                            .map(|(path, kind)| {
                                let (label, color) = match kind {
                                    Difference::Left => ("Left only", t.accent),
                                    Difference::Right => ("Right only", t.blue),
                                    Difference::Type => ("File vs folder", t.error),
                                    Difference::Content => ("Different content", t.error),
                                };
                                div()
                                    .flex()
                                    .h(px(27.))
                                    .items_center()
                                    .text_sm()
                                    .child(div().w(px(140.)).text_color(rgb(color)).child(label))
                                    .child(
                                        div().flex_1().truncate().child(path.display().to_string()),
                                    )
                            })
                            .collect::<Vec<_>>()
                    });
                    let hint = "Copy missing items including hidden files and entire folders. Conflicts are skipped.";
                    card = card
                        .child(
                            uniform_list("differences", diff.rows.len(), rows)
                                .h(px(150.))
                                .w_full()
                                .bg(rgb(t.surface)),
                        )
                        .child(div().text_xs().text_color(rgb(t.muted)).child(hint));
                    for (id, label, enabled, rightward) in [
                        ("sync-right", "Left → Right", left > 0, Some(true)),
                        ("sync-left", "Right → Left", right > 0, Some(false)),
                        ("sync-both", "Sync both", left > 0 || right > 0, None),
                    ] {
                        actions =
                            actions.child(
                                button(id, label, t)
                                    .bg(rgb(t.surface))
                                    .when(!enabled, |b| b.opacity(0.4).cursor_default())
                                    .when(enabled, |b| {
                                        b.text_color(rgb(t.accent)).on_click(cx.listener(
                                            move |s, _, _, cx| s.sync_missing(rightward, cx),
                                        ))
                                    }),
                            );
                    }
                }
            }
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
    use super::Workspace;
    use gpui::{Modifiers, TestAppContext};
    use std::fs;

    #[gpui::test]
    fn compare_cancel_and_sync(cx: &mut TestAppContext) {
        let l = tempfile::tempdir().unwrap();
        let r = tempfile::tempdir().unwrap();
        fs::write(l.path().join("a"), "left").unwrap();
        fs::write(r.path().join("b"), "right").unwrap();
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(l.path().to_owned(), w, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("f6");
        cx.run_until_parked();
        ws.update(cx, |s, cx| {
            s.panes[1].update(cx, |b, cx| b.visit(r.path().to_owned(), cx))
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("f7 escape");
        cx.run_until_parked();
        ws.read_with(cx, |s, _| assert!(s.ops.comparison.is_none()));
        cx.simulate_keystrokes("f7");
        cx.run_until_parked();
        let button = cx.debug_bounds("sync-right").unwrap().center();
        cx.simulate_click(button, Modifiers::none());
        cx.run_until_parked();
        assert_eq!(fs::read_to_string(r.path().join("a")).unwrap(), "left");
        assert!(!l.path().join("b").exists());
        ws.read_with(cx, |s, _| assert_eq!(s.ops.undo.len(), 1));
        fs::write(l.path().join("c"), "third").unwrap();
        fs::write(l.path().join("conflict"), "one").unwrap();
        fs::write(r.path().join("conflict"), "two").unwrap();
        cx.simulate_keystrokes("f7");
        cx.run_until_parked();
        let both = cx.debug_bounds("sync-both").unwrap().center();
        cx.simulate_click(both, Modifiers::none());
        cx.run_until_parked();
        assert_eq!(fs::read_to_string(l.path().join("b")).unwrap(), "right");
        assert_eq!(fs::read_to_string(r.path().join("c")).unwrap(), "third");
        assert_eq!(
            fs::read_to_string(r.path().join("conflict")).unwrap(),
            "two"
        );
        assert_eq!(
            fs::read_to_string(l.path().join("conflict")).unwrap(),
            "one"
        );
        ws.read_with(cx, |s, _| assert_eq!(s.ops.undo.len(), 2));
    }
}
