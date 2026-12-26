use super::*;
use std::collections::VecDeque;

pub(super) fn matches_cut(clipboard: &Option<native::Files>, jobs: &[Step]) -> bool {
    let Some((paths, Transfer::Cut)) = clipboard else {
        return false;
    };
    paths.len() == jobs.len()
        && paths.iter().zip(jobs).all(
            |(path, job)| matches!(job.operation(),Operation::Paste{source,..} if source==path),
        )
}

struct Request {
    id: usize,
    paths: Vec<PathBuf>,
    parent: PathBuf,
    mode: Transfer,
    clipboard: bool,
}

impl Request {
    fn summary(&self) -> String {
        let verb = if self.mode == Transfer::Copy {
            "Copy"
        } else {
            "Move"
        };
        let name = self.paths[0]
            .file_name()
            .unwrap_or_default()
            .to_string_lossy();
        let extra = if self.paths.len() > 1 {
            format!(" + {}", self.paths.len() - 1)
        } else {
            String::new()
        };
        format!("{verb}   {name}{extra}   →   {}", self.parent.display())
    }
}

#[derive(Default)]
pub(super) struct Queue {
    next_id: usize,
    current: Option<(Transfer, String)>,
    pending: VecDeque<Request>,
    pub(super) open: bool,
    pause: bool,
    pub(super) limit: u64,
}

impl Queue {
    pub(super) fn active(&self) -> bool {
        self.current.is_some()
    }
    pub(super) fn waiting(&self) -> usize {
        self.pending.len()
    }
    pub(super) fn label(&self) -> Option<&'static str> {
        self.current.as_ref().map(|(mode, _)| {
            if *mode == Transfer::Copy {
                "Copying"
            } else {
                "Moving"
            }
        })
    }
    fn clear(&mut self) {
        self.pending.clear();
        self.pause = false;
    }
}

impl Workspace {
    pub(in crate::panes) fn setup_background(&self, window: &Window, cx: &mut Context<Self>) {
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            let Some(ws) = weak.upgrade() else {
                return true;
            };
            let state = ws.read(cx);
            if !state.ops.queue.active() {
                return true;
            }
            if state.ops.conflict.is_none()
                && state
                    .ops
                    .running
                    .as_ref()
                    .is_some_and(|a| !a.control.paused())
            {
                window.minimize_window();
            } else {
                ws.update(cx, |s, cx| s.open_queue(cx));
            }
            false
        });
        cx.on_release(|s, _| {
            if let Some(active) = &s.ops.running {
                active.control.cancel();
            }
        })
        .detach();
    }

    fn set_queue_limit(&mut self, limit: u64, cx: &mut Context<Self>) {
        self.ops.queue.limit = limit;
        if self.ops.queue.active()
            && let Some(active) = &self.ops.running
        {
            active.control.set_limit(limit);
        }
        cx.notify();
    }

    fn prioritize(&mut self, id: usize, cx: &mut Context<Self>) {
        let pending = &mut self.ops.queue.pending;
        if let Some(i) = pending.iter().position(|r| r.id == id)
            && let Some(request) = pending.remove(i)
        {
            pending.push_front(request);
            cx.notify();
        }
    }

    pub(super) fn open_queue(&mut self, cx: &mut Context<Self>) {
        self.ops.queue.open = true;
        cx.notify();
    }

    pub(super) fn enqueue(
        &mut self,
        paths: Vec<PathBuf>,
        parent: PathBuf,
        mode: Transfer,
        clipboard: bool,
        cx: &mut Context<Self>,
    ) {
        let q = &mut self.ops.queue;
        q.next_id += 1;
        q.pending.push_back(Request {
            id: q.next_id,
            paths,
            parent,
            mode,
            clipboard,
        });
        self.next_transfer(cx);
        cx.notify();
    }

    fn next_transfer(&mut self, cx: &mut Context<Self>) {
        let q = &mut self.ops.queue;
        if self.ops.running.is_some() || q.pause {
            return;
        }
        let Some(request) = q.pending.pop_front() else {
            return;
        };
        q.current = Some((request.mode, request.summary()));
        let jobs = request
            .paths
            .into_iter()
            .map(|source| Operation::Paste {
                source,
                parent: request.parent.clone(),
                mode: request.mode,
            })
            .collect();
        self.start(jobs, request.clipboard && request.mode == Transfer::Cut, cx);
    }

    pub(super) fn finish_transfer(&mut self, success: bool, cx: &mut Context<Self>) {
        let q = &mut self.ops.queue;
        if q.current.take().is_none() {
            return;
        }
        if q.waiting() == 0 {
            q.pause = false;
            return;
        }
        if !success {
            q.pause = true;
        }
        self.next_transfer(cx);
    }

    pub(super) fn queue_button(&self, t: Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let q = &self.ops.queue;
        button(
            "queue",
            if q.pause
                || self
                    .ops
                    .running
                    .as_ref()
                    .is_some_and(|a| a.control.paused())
            {
                "Paused"
            } else {
                "Queue"
            },
            t,
        )
        .gap_1()
        .child(q.waiting().to_string())
        .text_color(rgb(t.accent))
        .on_click(cx.listener(|s, _, _, cx| s.open_queue(cx)))
    }

    pub(super) fn queue_card(&self, t: Palette, cx: &mut Context<Self>) -> Div {
        let q = &self.ops.queue;
        let mut header = div().flex().items_center().gap_1().child(
            div()
                .flex_1()
                .text_lg()
                .font_weight(FontWeight::BOLD)
                .child(format!("Transfer queue · {} waiting", q.waiting())),
        );
        if q.waiting() > 0 {
            header = header
                .child(
                    button(
                        "queue-pause",
                        if q.pause {
                            "Resume"
                        } else {
                            "Pause after current"
                        },
                        t,
                    )
                    .on_click(cx.listener(|s, _, _, cx| {
                        if s.ops.queue.waiting() == 0
                            || (s.ops.running.is_some() && !s.ops.queue.active())
                        {
                            return;
                        }
                        s.ops.queue.pause = !s.ops.queue.pause;
                        s.next_transfer(cx);
                        cx.notify();
                    })),
                )
                .child(
                    button("queue-clear", "Clear waiting", t).on_click(cx.listener(
                        |s, _, _, cx| {
                            s.ops.queue.clear();
                            cx.notify();
                        },
                    )),
                );
        }
        header = header.child(button("queue-close", "Close", t).on_click(cx.listener(
            |s, _, _, cx| {
                s.ops.queue.open = false;
                cx.notify();
            },
        )));
        let mut card = div()
            .w(px(686.))
            .p_4()
            .rounded_xl()
            .shadow_lg()
            .border_1()
            .border_color(rgb(t.line))
            .bg(rgb(t.canvas))
            .flex()
            .flex_col()
            .gap_2()
            .child(header);
        let mut speeds = div()
            .flex()
            .items_center()
            .gap_1()
            .text_xs()
            .child("Copy limit");
        for (id, label, kib) in [
            ("rate-off", "Unlimited", 0),
            ("rate-low", "256 KiB/s", 256),
            ("rate-one", "1 MiB/s", 1024),
            ("rate-five", "5 MiB/s", 5120),
            ("rate-ten", "10 MiB/s", 10240),
            ("rate-fifty", "50 MiB/s", 51200),
        ] {
            let rate = kib * 1024;
            speeds = speeds.child(
                button(id, label, t)
                    .px_2()
                    .when(q.limit == rate, |b| {
                        b.bg(rgb(t.surface)).text_color(rgb(t.accent))
                    })
                    .on_click(cx.listener(move |s, _, _, cx| s.set_queue_limit(rate, cx))),
            );
        }
        card = card.child(speeds);
        if let Some((_, summary)) = &q.current
            && let Some(active) = &self.ops.running
        {
            let control = active.control.clone();
            let progress = control.snapshot();
            let text = format!(
                "{} / {}   ·   {}   ·   {}",
                progress.item.max(1),
                active.total,
                progress.name,
                view::bytes(progress.bytes)
            );
            card = card.child(
                div()
                    .rounded_md()
                    .bg(rgb(t.surface))
                    .p_2()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .truncate()
                                    .text_color(rgb(t.accent))
                                    .child(summary.clone()),
                            )
                            .child(div().truncate().text_xs().child(text)),
                    )
                    .when(!control.cancelled(), |row| {
                        let c = control.clone();
                        row.child(
                            button(
                                "current-pause",
                                if c.paused() {
                                    "Resume now"
                                } else {
                                    "Pause now"
                                },
                                t,
                            )
                            .on_click(cx.listener(
                                move |_, _, _, cx| {
                                    c.set_paused(!c.paused());
                                    cx.notify();
                                },
                            )),
                        )
                        .child(
                            button("queue-background", "Background", t).on_click(cx.listener(
                                |s, _, window, cx| {
                                    s.ops.queue.open = false;
                                    window.minimize_window();
                                    cx.notify();
                                },
                            )),
                        )
                    })
                    .child(
                        button(
                            "queue-cancel",
                            if control.cancelled() {
                                "Stopping…"
                            } else {
                                "Cancel current"
                            },
                            t,
                        )
                        .on_click(cx.listener(move |_, _, _, cx| {
                            control.cancel();
                            cx.notify();
                        })),
                    ),
            );
        } else if q.waiting() == 0 {
            card = card.child("No transfers waiting.");
        }
        if !q.active() && !self.ops.status.is_empty() {
            card = card.child(
                div()
                    .truncate()
                    .text_color(rgb(if self.ops.failed { t.error } else { t.muted }))
                    .child(self.ops.status.clone()),
            );
        }
        if q.waiting() > 0 {
            let rows =
                cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                    range
                        .filter_map(|index| {
                            let item = s.ops.queue.pending.get(index)?;
                            let id = item.id;
                            Some(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .h(px(38.))
                                    .child(div().flex_1().min_w_0().truncate().child(format!(
                                        "{}.  {}",
                                        index + 1,
                                        item.summary()
                                    )))
                                    .when(index > 0, |row| {
                                        row.child(
                                            div()
                                                .id(("run-next", id))
                                                .cursor_pointer()
                                                .px_2()
                                                .text_color(rgb(t.accent))
                                                .child("Run next")
                                                .on_click(cx.listener(move |s, _, _, cx| {
                                                    s.prioritize(id, cx)
                                                })),
                                        )
                                    })
                                    .child(
                                        div()
                                            .id(("remove-waiting", id))
                                            .cursor_pointer()
                                            .text_color(rgb(t.error))
                                            .child("Remove")
                                            .on_click(cx.listener(move |s, _, _, cx| {
                                                let queue = &mut s.ops.queue;
                                                queue.pending.retain(|job| job.id != id);
                                                if queue.pending.is_empty() {
                                                    queue.pause = false;
                                                }
                                                cx.notify();
                                            })),
                                    ),
                            )
                        })
                        .collect::<Vec<_>>()
                });
            card = card.child(
                uniform_list("queue-list", q.waiting(), rows)
                    .w_full()
                    .h(px(154.)),
            );
        }
        let hint = if q.pause {
            "Paused. Resume starts the next waiting transfer once the current one ends."
        } else {
            "Close to keep browsing. Background minimizes FilePika. F10 reopens the queue."
        };
        card = card.child(div().text_xs().text_color(rgb(t.muted)).child(hint));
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
    use super::{Transfer, Workspace};
    use gpui::{Modifiers, TestAppContext};
    use std::fs;

    #[gpui::test]
    fn queue_controls_follow_the_active_batch(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let out = root.join("out");
        fs::create_dir(&out).unwrap();
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(root.to_owned(), w, cx));
        cx.run_until_parked();
        ws.update(cx, |s, cx| {
            s.set_queue_limit(1024 * 1024, cx);
            for name in ["a", "b", "c"] {
                fs::write(root.join(name), name).unwrap();
                s.transfer(
                    vec![root.join(name)],
                    out.clone(),
                    Transfer::Copy,
                    false,
                    cx,
                );
            }
            let last = s.ops.queue.pending.back().unwrap().id;
            s.prioritize(last, cx);
            assert_eq!(s.ops.queue.pending.front().unwrap().id, last);
            let c = s.ops.running.as_ref().unwrap().control.clone();
            c.set_paused(true);
            s.set_queue_limit(0, cx);
            assert!(c.paused());
            c.set_paused(false);
        });
        cx.run_until_parked();
        for name in ["a", "b", "c"] {
            assert!(out.join(name).exists());
        }
    }

    #[gpui::test]
    fn batches_run_in_order_and_leave_new_clipboard_intact(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let first = root.join("first");
        let second = root.join("second");
        let output = root.join("output");
        fs::create_dir(&output).unwrap();
        fs::write(&first, "a").unwrap();
        fs::write(&second, "b").unwrap();
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(root.to_owned(), w, cx));
        cx.run_until_parked();
        ws.update(cx, |s, cx| {
            s.ops.clipboard = Some((vec![first.clone()], Transfer::Cut));
            s.transfer(vec![first.clone()], output.clone(), Transfer::Cut, true, cx);
            s.ops.clipboard = Some((vec![second.clone()], Transfer::Copy));
            s.transfer(
                vec![output.join("first")],
                root.to_owned(),
                Transfer::Copy,
                false,
                cx,
            );
            assert_eq!(s.ops.queue.waiting(), 1);
        });
        cx.run_until_parked();
        assert_eq!(fs::read(&first).unwrap(), b"a");
        assert_eq!(fs::read(output.join("first")).unwrap(), b"a");
        ws.read_with(cx, |s, _| {
            assert_eq!(s.ops.undo.len(), 2);
            assert!(!s.ops.queue.active());
            assert_eq!(s.ops.clipboard, Some((vec![second], Transfer::Copy)));
        });
    }

    #[gpui::test]
    fn conflict_pauses_waiting_transfers_until_resume(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let out = root.join("out");
        fs::create_dir(&out).unwrap();
        fs::write(root.join("a"), "new").unwrap();
        fs::write(out.join("a"), "kept").unwrap();
        fs::write(root.join("b"), "next").unwrap();
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(root.to_owned(), w, cx));
        cx.run_until_parked();
        ws.update(cx, |s, cx| {
            for name in ["a", "b"] {
                s.transfer(
                    vec![root.join(name)],
                    out.clone(),
                    Transfer::Copy,
                    false,
                    cx,
                );
            }
        });
        cx.run_until_parked();
        assert!(!out.join("b").exists());
        assert_eq!(fs::read(out.join("a")).unwrap(), b"kept");
        assert!(cx.debug_bounds("conflict-cancel").is_some());
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        ws.read_with(cx, |s, _| assert!(s.ops.queue.pause));
        cx.simulate_keystrokes("f10");
        cx.run_until_parked();
        let resume = cx.debug_bounds("queue-pause").unwrap().center();
        cx.simulate_click(resume, Modifiers::none());
        cx.run_until_parked();
        assert_eq!(fs::read(out.join("b")).unwrap(), b"next");
        ws.read_with(cx, |s, _| assert_eq!(s.ops.queue.waiting(), 0));
    }

    #[gpui::test]
    fn cancel_then_clear_never_starts_next_batch(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let out = root.join("out");
        fs::create_dir(&out).unwrap();
        fs::write(root.join("a"), "first").unwrap();
        fs::write(root.join("b"), "second").unwrap();
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(root.to_owned(), w, cx));
        cx.run_until_parked();
        ws.update(cx, |s, cx| {
            for name in ["a", "b"] {
                s.transfer(
                    vec![root.join(name)],
                    out.clone(),
                    Transfer::Copy,
                    false,
                    cx,
                );
            }
            s.ops.running.as_ref().unwrap().control.cancel();
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("f10");
        cx.run_until_parked();
        let clear = cx.debug_bounds("queue-clear").unwrap().center();
        cx.simulate_click(clear, Modifiers::none());
        cx.run_until_parked();
        ws.read_with(cx, |s, _| assert_eq!(s.ops.queue.waiting(), 0));
        assert!(!out.join("b").exists());
    }
}
