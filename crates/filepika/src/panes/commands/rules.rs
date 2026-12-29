use super::*;
use filepika_core::operations::automation::{Rule, Scan, Watch};
use std::time::Duration;

pub(super) struct ActiveRule {
    rule: Rule,
    _task: Task<()>,
}
pub(super) struct Panel {
    roots: Option<[PathBuf; 2]>,
    extensions: Prompt,
    moving: bool,
    preview: Option<(Rule, Scan)>,
    request: Option<Arc<()>>,
    message: String,
}

impl Panel {
    fn invalidate(&mut self) {
        self.preview = None;
        self.request = None;
        self.message.clear();
    }
}

fn label(rule: &Rule) -> String {
    format!(
        "{}  .{}    {} → {}",
        if rule.moving { "Move" } else { "Copy" },
        rule.extensions.join(", ."),
        rule.source.display(),
        rule.target.display()
    )
}

impl Workspace {
    pub(in crate::panes) fn open_rules(&mut self, cx: &mut Context<Self>) {
        self.ops.menu = None;
        let roots = self
            .split
            .then(|| {
                [self.active, self.active ^ 1].map(|i| {
                    self.panes[i]
                        .read(cx)
                        .current()
                        .history
                        .current()
                        .to_owned()
                })
            })
            .filter(|roots| roots.iter().all(|path| archive_source(path, cx).is_none()));
        self.ops.rules = Some(Panel {
            roots,
            extensions: field("pdf".into()),
            moving: false,
            preview: None,
            request: None,
            message: String::new(),
        });
        cx.notify();
    }

    pub(super) fn rule_key(&mut self, k: &Keystroke, cx: &mut Context<Self>) {
        match k.key.as_str() {
            "escape" => self.ops.rules = None,
            "enter" => self.preview_rule(None, cx),
            _ => {
                let panel = self.ops.rules.as_mut().unwrap();
                let old = panel.extensions.text.clone();
                panel.extensions.edit(k, cx);
                if old != panel.extensions.text {
                    panel.invalidate();
                }
            }
        }
    }

    fn preview_rule(&mut self, saved: Option<Rule>, cx: &mut Context<Self>) {
        let Some(panel) = &mut self.ops.rules else {
            return;
        };
        panel.invalidate();
        let rule = if let Some(rule) = saved {
            rule
        } else {
            let Some([source, target]) = &panel.roots else {
                return;
            };
            match Rule::new(
                source.clone(),
                target.clone(),
                &panel.extensions.text,
                panel.moving,
            ) {
                Ok(rule) => rule,
                Err(e) => {
                    panel.message = e.to_string();
                    cx.notify();
                    return;
                }
            }
        };
        let id = Arc::new(());
        panel.request = Some(id.clone());
        panel.message = "Checking files…".into();
        cx.notify();
        let task = cx.background_spawn(async move {
            let result = rule.scan();
            (rule, result)
        });
        cx.spawn(async move |this, cx| {
            let (rule, result) = task.await;
            let _ = this.update(cx, |s, cx| {
                let Some(panel) = &mut s.ops.rules else {
                    return;
                };
                if !panel
                    .request
                    .as_ref()
                    .is_some_and(|token| Arc::ptr_eq(token, &id))
                {
                    return;
                }
                panel.request = None;
                match result {
                    Ok(scan) => {
                        panel.message = format!(
                            "{} ready · {} occupied destinations skipped",
                            scan.paths().len(),
                            scan.skipped()
                        );
                        panel.preview = Some((rule, scan));
                    }
                    Err(e) => panel.message = e.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn apply_rule(&mut self, watch: bool, cx: &mut Context<Self>) {
        let Some(panel) = &mut self.ops.rules else {
            return;
        };
        if self.ops.running.is_some() || self.ops.queue.waiting() > 0 {
            panel.message = "Wait for transfers to finish.".into();
            cx.notify();
            return;
        }
        let Some((rule, scan)) = panel.preview.take() else {
            return;
        };
        if watch {
            if self.ops.watches.iter().any(|w| {
                w.rule.target == rule.source
                    || w.rule.source == rule.target
                    || (w.rule.source == rule.source
                        && w.rule
                            .extensions
                            .iter()
                            .any(|e| rule.extensions.contains(e)))
            }) {
                panel.message = "Pause overlapping or chained rules first.".into();
                panel.preview = Some((rule, scan));
            } else {
                let lib = cx.global_mut::<Library>();
                if !lib.rules.contains(&rule) {
                    lib.rules.push(rule.clone());
                    lib.save();
                }
                self.start_watch(rule, scan, cx);
                self.ops.rules = None;
                self.ops.status = "Watching for new files".into();
            }
        } else {
            let jobs = scan.jobs(&rule);
            self.ops.rules = None;
            self.run(jobs, false, Direction::Forward, "Rule · ", cx);
        }
        cx.notify();
    }

    fn start_watch(&mut self, rule: Rule, scan: Scan, cx: &mut Context<Self>) {
        let mut watch = Watch::new(rule.clone(), scan);
        let task = cx.spawn(async move |this, cx| {
            // Recheck the baseline at activation: files added while the
            // preview was open must not be treated as new arrivals.
            let mut starting = true;
            loop {
                if !starting {
                    cx.background_executor().timer(Duration::from_secs(4)).await;
                }
                let rule = watch.rule.clone();
                let next = cx
                    .background_executor()
                    .spawn(async move { rule.scan() })
                    .await;
                let keep = this.update(cx, |s, cx| {
                    let ops = &s.ops;
                    // A watcher must not start a batch over an interactive command.
                    if !starting
                        && (ops.running.is_some()
                            || ops.queue.waiting() > 0
                            || ops.prompt.is_some()
                            || ops.menu.is_some()
                            || ops.rules.is_some()
                            || ops.bulk.is_some()
                            || ops.organize.is_some()
                            || ops.recovery.is_some()
                            || ops.storage.is_some()
                            || ops.cleanup.is_some()
                            || ops.gallery.is_some()
                            || ops.diff.is_some()
                            || ops.comparison.is_some()
                            || ops.network.is_some()
                            || ops.studio.is_some()
                            || ops.share.is_some()
                            || ops.quick.is_some()
                            || ops.encryption.is_some()
                            || ops.plugins.is_some()
                            || ops.archive.is_some()
                            || ops.analysis.is_some()
                            || ops.palette.is_some()
                            || ops.conflict.is_some()
                            || ops.queue.open
                            || s.preferences.is_some())
                    {
                        return true;
                    }
                    let result = next.and_then(|scan| {
                        if starting {
                            watch.reset(scan)?;
                            starting = false;
                            Ok(Vec::new())
                        } else {
                            watch.advance(scan)
                        }
                    });
                    match result {
                        Ok(jobs) => {
                            if !jobs.is_empty() {
                                s.run(jobs, false, Direction::Forward, "Automatic · ", cx);
                            }
                            true
                        }
                        Err(e) => {
                            s.ops.watches.retain(|w| w.rule != watch.rule);
                            s.ops.failed = true;
                            s.ops.status = format!("Rule paused · {e}");
                            cx.notify();
                            false
                        }
                    }
                });
                if !matches!(keep, Ok(true)) {
                    break;
                }
            }
        });
        self.ops.watches.push(ActiveRule { rule, _task: task });
    }

    pub(super) fn rules_card(&self, panel: &Panel, t: Palette, cx: &mut Context<Self>) -> Div {
        let mut card = div()
            .flex()
            .flex_col()
            .gap_2()
            .w(px(680.))
            .max_h(relative(0.96))
            .p_4()
            .bg(rgb(t.canvas))
            .rounded_xl()
            .shadow_lg()
            .text_sm()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::BOLD)
                            .child("Automation Rules"),
                    )
                    .child(button("close-rules", "Close", t).on_click(cx.listener(
                        |s, _, _, cx| {
                            s.ops.rules = None;
                            cx.notify();
                        },
                    ))),
            );
        let mut saved = div().id("saved-rules").max_h(px(116.)).overflow_y_scroll();
        for (i, rule) in cx.global::<Library>().rules.iter().enumerate() {
            let active = self.ops.watches.iter().any(|w| &w.rule == rule);
            let preview = rule.clone();
            let remove = rule.clone();
            saved = saved.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().truncate().text_xs().child(label(rule)))
                    .child(
                        div()
                            .id(("rule-preview", i))
                            .debug_selector(move || format!("rule-preview-{i}"))
                            .cursor_pointer()
                            .px_2()
                            .py_1()
                            .text_color(rgb(t.accent))
                            .child(if active { "Pause" } else { "Preview" })
                            .on_click(cx.listener(move |s, _, _, cx| {
                                if active {
                                    s.ops.watches.retain(|w| w.rule != preview);
                                    cx.notify();
                                } else {
                                    s.preview_rule(Some(preview.clone()), cx);
                                }
                            })),
                    )
                    .child(
                        div()
                            .id(("remove-rule", i))
                            .cursor_pointer()
                            .px_2()
                            .py_1()
                            .text_color(rgb(t.muted))
                            .child("Remove")
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.ops.watches.retain(|w| w.rule != remove);
                                let lib = cx.global_mut::<Library>();
                                lib.rules.retain(|r| r != &remove);
                                lib.save();
                                s.ops.rules.as_mut().unwrap().invalidate();
                                cx.notify();
                            })),
                    ),
            );
        }
        card = card.child(saved);
        if let Some([from, to]) = &panel.roots {
            card = card
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(t.muted))
                        .child("New rule · Extensions separated by commas · Top-level files only"),
                )
                .child(div().truncate().child(format!("From   {}", from.display())))
                .child(
                    div()
                        .truncate()
                        .child(format!("To        {}", to.display())),
                )
                .child(
                    div()
                        .flex()
                        .gap_1()
                        .items_center()
                        .child(div().flex_1().min_w_0().child(panel.extensions.input(t)))
                        .children(
                            [(false, "rule-copy", "Copy"), (true, "rule-move", "Move")]
                                .into_iter()
                                .map(|(moving, id, text)| {
                                    button(id, text, t)
                                        .when(moving == panel.moving, |el| el.bg(rgb(t.active)))
                                        .on_click(cx.listener(move |s, _, _, cx| {
                                            let p = s.ops.rules.as_mut().unwrap();
                                            p.invalidate();
                                            p.moving = moving;
                                            cx.notify();
                                        }))
                                }),
                        )
                        .child(button("rule-swap", "Swap", t).on_click(cx.listener(
                            |s, _, _, cx| {
                                let p = s.ops.rules.as_mut().unwrap();
                                p.invalidate();
                                p.roots.as_mut().unwrap().swap(0, 1);
                                cx.notify();
                            },
                        )))
                        .child(
                            button("rule-check", "Preview", t)
                                .bg(rgb(t.active))
                                .on_click(cx.listener(|s, _, _, cx| s.preview_rule(None, cx))),
                        ),
                );
        } else {
            card = card.child("Use F6 to open two local folders to create a rule.");
        }
        card = card.child(
            div()
                .text_xs()
                .text_color(rgb(t.accent))
                .child(panel.message.clone()),
        );
        if let Some((rule, scan)) = &panel.preview {
            let save = rule.clone();
            let mut actions = div().flex().gap_2().justify_end();
            if !cx.global::<Library>().rules.contains(rule) {
                actions = actions.child(button("rule-save", "Save rule", t).on_click(cx.listener(
                    move |_, _, _, cx| {
                        let lib = cx.global_mut::<Library>();
                        if !lib.rules.contains(&save) {
                            lib.rules.push(save.clone());
                            lib.save();
                        }
                        cx.notify();
                    },
                )));
            }
            if scan.paths().len() > 0 {
                actions = actions.child(
                    button(
                        "rule-run",
                        if rule.moving { "Move now" } else { "Copy now" },
                        t,
                    )
                    .bg(rgb(t.active))
                    .on_click(cx.listener(|s, _, _, cx| s.apply_rule(false, cx))),
                );
            }
            if !self.ops.watches.iter().any(|w| &w.rule == rule) {
                actions = actions.child(
                    button("rule-watch", "Watch new files", t)
                        .bg(rgb(t.active))
                        .on_click(cx.listener(|s, _, _, cx| s.apply_rule(true, cx))),
                );
            }
            card = card
                .child(div().text_xs().child(label(rule)))
                .child(
                    div()
                        .id("rule-files")
                        .max_h(px(90.))
                        .overflow_y_scroll()
                        .children(scan.paths().take(100).map(|p| {
                            div()
                                .truncate()
                                .child(p.file_name().unwrap().to_string_lossy().into_owned())
                        })),
                )
                .child(actions);
        }
        card=card.child(div().text_xs().text_color(rgb(t.muted)).child("Preview shows up to 100 names. Watch saves the rule for new files this session. Undo pauses all watches."));
        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x00000088))
            .flex()
            .items_center()
            .justify_center()
            .child(card)
    }
}

#[cfg(test)]
mod tests {
    use super::{Duration, Library, Workspace};
    use gpui::{Modifiers, TestAppContext};
    use std::fs;

    #[gpui::test]
    fn automation_preview_watch_and_history(cx: &mut TestAppContext) {
        let left = tempfile::tempdir().unwrap();
        let right = tempfile::tempdir().unwrap();
        fs::write(left.path().join("old.pdf"), "old").unwrap();
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(left.path().to_owned(), w, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("f6");
        cx.run_until_parked();
        ws.update(cx, |s, cx| {
            s.active = 0;
            s.panes[1].update(cx, |b, cx| b.visit(right.path().to_owned(), cx));
        });
        cx.run_until_parked();
        for id in [
            "automation",
            "rule-move",
            "rule-check",
            "rule-save",
            "rule-watch",
        ] {
            let point = cx
                .debug_bounds(id)
                .unwrap_or_else(|| panic!("Missing {id}"))
                .center();
            cx.simulate_click(point, Modifiers::none());
            cx.run_until_parked();
        }
        ws.read_with(cx, |s, cx| {
            assert_eq!(cx.global::<Library>().rules.len(), 1);
            assert_eq!(s.ops.watches.len(), 1);
        });
        let file = left.path().join("new.pdf");
        fs::write(&file, "new").unwrap();
        for _ in 0..2 {
            cx.dispatcher.advance_clock(Duration::from_secs(4));
            cx.run_until_parked();
        }
        assert!(left.path().join("old.pdf").exists());
        assert!(!file.exists());
        assert!(right.path().join("new.pdf").exists());
        cx.simulate_keystrokes("ctrl-z");
        cx.run_until_parked();
        assert!(file.exists());
        ws.read_with(cx, |s, cx| {
            assert!(s.ops.watches.is_empty());
            let items = &cx.global::<Library>().activity;
            assert_eq!(items.len(), 2);
            assert!(items[0].action.contains("Undo"));
            assert!(items[1].action.contains("Automatic"));
            assert!(items[1].detail.contains("new.pdf"));
        });
        for id in [
            "file-history",
            "clear-history",
            "close-history",
            "automation",
            "rule-preview-0",
            "rule-run",
        ] {
            let point = cx
                .debug_bounds(id)
                .unwrap_or_else(|| panic!("Missing {id}"))
                .center();
            cx.simulate_click(point, Modifiers::none());
            cx.run_until_parked();
        }
        assert!(right.path().join("old.pdf").exists());
        ws.read_with(cx, |_, cx| {
            assert_eq!(cx.global::<Library>().activity.len(), 2)
        });
    }
}
