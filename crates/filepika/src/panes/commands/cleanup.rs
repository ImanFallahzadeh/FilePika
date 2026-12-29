use super::*;
use filepika_core::operations::cleanup::{self, Kind, Outcome, Report, Scope};
use std::collections::BTreeSet;

#[derive(Default)]
pub(super) struct Panel {
    folder: Option<PathBuf>,
    source: Option<Scope>,
    roots: Vec<PathBuf>,
    report: Report,
    filter: Option<Kind>,
    selected: BTreeSet<usize>,
    visible: Vec<usize>,
    inspect: Option<usize>,
    review: bool,
    control: Option<Arc<Control>>,
    outcome: Option<Outcome>,
    message: String,
    generation: usize,
}
impl Drop for Panel {
    fn drop(&mut self) {
        if let Some(c) = &self.control {
            c.cancel();
        }
    }
}
fn roots(scope: Scope, folder: Option<PathBuf>) -> Vec<PathBuf> {
    let single = match scope {
        Scope::Folder => folder,
        Scope::Downloads => dirs::download_dir(),
        Scope::Temp => Some(std::env::temp_dir()),
        Scope::Cache => dirs::cache_dir(),
        Scope::AppData => {
            let mut dirs: Vec<_> = [dirs::data_local_dir(), dirs::data_dir()]
                .into_iter()
                .flatten()
                .collect();
            dirs.dedup();
            return dirs;
        }
    };
    single.into_iter().collect()
}

impl Panel {
    fn filter(&mut self, kind: Option<Kind>) {
        self.filter = kind;
        self.inspect = None;
        self.generation += 1;
        self.visible = if self.review {
            self.selected.iter().copied().collect()
        } else {
            self.report
                .items
                .iter()
                .enumerate()
                .filter_map(|(i, f)| kind.is_none_or(|k| k == f.kind).then_some(i))
                .collect()
        };
    }
    fn toggle(&mut self, i: usize) {
        self.inspect = Some(i);
        if !self.review && !self.selected.remove(&i) {
            self.selected.insert(i);
        }
    }
    fn selection_size(&self) -> u64 {
        self.selected.iter().fold(0u64, |sum, &i| {
            sum.saturating_add(self.report.items[i].bytes)
        })
    }
}
impl Workspace {
    pub(super) fn open_cleanup(&mut self, cx: &mut Context<Self>) {
        self.ops.menu = None;
        let folder = self.panes[self.active]
            .read(cx)
            .current()
            .history
            .current()
            .to_owned();
        let mut p = Panel::default();
        p.folder = archive_source(&folder, cx).is_none().then_some(folder);
        self.ops.cleanup = Some(p);
        cx.notify();
    }
    pub(super) fn close_cleanup(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = &mut self.ops.cleanup {
            if let Some(c) = &p.control {
                c.cancel();
            } else if p.review {
                p.review = false;
                p.filter(p.filter);
            } else {
                self.ops.cleanup = None;
            }
        }
        cx.notify();
    }
    fn scan_cleanup(&mut self, scope: Scope, cx: &mut Context<Self>) {
        let Some(p) = &mut self.ops.cleanup else {
            return;
        };
        if p.control.is_some() || p.review {
            return;
        }
        let roots = roots(scope, p.folder.clone());
        p.report = Report::default();
        p.selected.clear();
        p.filter(None);
        p.source = Some(scope);
        p.roots = roots.clone();
        p.message.clear();
        p.outcome = None;
        let control = Arc::new(Control::default());
        p.control = Some(control.clone());
        Self::poll_progress(&control, cx);
        cx.notify();
        let task = cx.background_spawn(async move {
            if roots.is_empty() {
                return Err("Location unavailable".to_string());
            }
            let mut all = Report::default();
            for root in roots {
                let r = cleanup::scan(&root, scope, &control).map_err(|e| e.to_string())?;
                all.items.extend(r.items);
                all.skipped += r.skipped;
                all.limited |= r.limited;
            }
            all.items
                .sort_unstable_by_key(|f| std::cmp::Reverse(f.bytes));
            Ok(all)
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |s, cx| {
                if let Some(p) = &mut s.ops.cleanup {
                    p.control = None;
                    match result {
                        Ok(r) => {
                            p.report = r;
                            p.filter(None);
                        }
                        Err(e) => p.message = e,
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }
    fn apply_cleanup(&mut self, cx: &mut Context<Self>) {
        let Some(p) = &mut self.ops.cleanup else {
            return;
        };
        if !p.review || p.control.is_some() || p.selected.is_empty() {
            return;
        }
        if self.ops.running.is_some() || self.ops.queue.active() {
            p.message = "Wait for the current file operation to finish.".into();
            cx.notify();
            return;
        }
        let items: Vec<_> = p
            .selected
            .iter()
            .map(|&i| p.report.items[i].clone())
            .collect();
        let control = Arc::new(Control::default());
        p.control = Some(control.clone());
        Self::poll_progress(&control, cx);
        cx.notify();
        let work = cx.background_spawn(async move { cleanup::trash_selected(&items, &control) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |s, cx| {
                if !result.moved.is_empty() {
                    let jobs: Vec<Step> = result
                        .moved
                        .iter()
                        .cloned()
                        .map(|path| Step::from(Operation::Trash(path)))
                        .collect();
                    let done: Vec<_> = (0..jobs.len()).collect();
                    s.ops.undo.clear();
                    s.ops.redo.clear();
                    let old = s.ops.clipboard.clone();
                    s.record_activity(&jobs, &done, "Smart Cleanup · ", cx);
                    s.finished(result.moved.iter().cloned().map(Operation::Trash), cx);
                    if let Err(e) = s.ops.system.reconcile(&old, &s.ops.clipboard) {
                        s.ops.status = format!("Clipboard not updated · {e}");
                    }
                }
                if let Some(p) = &mut s.ops.cleanup {
                    p.control = None;
                    p.review = false;
                    p.selected.clear();
                    p.report = Report::default();
                    p.filter(None);
                    p.message.clear();
                    p.outcome = Some(result);
                }
                cx.notify();
            });
        })
        .detach();
    }
}

fn row() -> Div {
    div().flex().gap_2().items_center()
}
fn note(text: impl Into<SharedString>, t: Palette) -> Div {
    div().text_xs().text_color(rgb(t.muted)).child(text.into())
}
impl Panel {
    fn list(&self, t: Palette, cx: &mut Context<Workspace>) -> impl IntoElement {
        let rows = cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
            let Some(p) = &s.ops.cleanup else {
                return vec![];
            };
            range
                .filter_map(|index| {
                    let &i = p.visible.get(index)?;
                    let f = &p.report.items[i];
                    let selected = p.selected.contains(&i);
                    let name = f.path().file_name()?.to_string_lossy().into_owned();
                    let path = f.path().parent()?.display().to_string();
                    Some(
                        row()
                            .id(("cleanup-item", i))
                            .debug_selector(move || format!("cleanup-{index}"))
                            .px_2()
                            .rounded_md()
                            .h(px(48.))
                            .cursor_pointer()
                            .when(selected, |r| r.bg(rgb(t.active)))
                            .hover(move |r| r.bg(rgb(t.hover)))
                            .child(
                                div()
                                    .w(px(18.))
                                    .text_color(rgb(t.accent))
                                    .child(if selected { "☑" } else { "☐" }),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(div().truncate().text_sm().child(name))
                                    .child(note(path, t).truncate()),
                            )
                            .child(note(f.kind.label(), t).w(px(100.)))
                            .child(note(format!("{} d", f.days), t).w(px(58.)))
                            .child(
                                div()
                                    .w(px(84.))
                                    .text_right()
                                    .text_sm()
                                    .child(view::bytes(f.bytes)),
                            )
                            .on_click(cx.listener(move |s, _, _, cx| {
                                if let Some(p) = &mut s.ops.cleanup {
                                    p.toggle(i);
                                    cx.notify();
                                }
                            })),
                    )
                })
                .collect::<Vec<_>>()
        });
        uniform_list(("cleanup-list", self.generation), self.visible.len(), rows)
            .h(px(240.))
            .w_full()
            .bg(rgb(t.surface))
    }
    pub(super) fn card(&self, t: Palette, cx: &mut Context<Workspace>) -> Div {
        let busy = self.control.is_some();
        let title = if self.review {
            "Review selection"
        } else {
            "Smart Cleanup"
        };
        let head = row()
            .child(
                div()
                    .flex_1()
                    .font_weight(FontWeight::BOLD)
                    .text_lg()
                    .child(title),
            )
            .child(
                button(
                    "cleanup-close",
                    if busy {
                        "Cancel"
                    } else if self.review {
                        "Back"
                    } else {
                        "Close"
                    },
                    t,
                )
                .on_click(cx.listener(|s, _, _, cx| s.close_cleanup(cx))),
            );
        let mut card = div()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .bg(rgb(t.canvas))
            .rounded_xl()
            .shadow_lg()
            .text_color(rgb(t.text))
            .child(head);
        if !busy && !self.review {
            let cache = if cfg!(windows) {
                Scope::AppData
            } else {
                Scope::Cache
            };
            card = card.child(
                row().text_sm().child(note("Scan", t)).children(
                    [
                        ("cleanup-folder", "This folder", Scope::Folder),
                        ("cleanup-downloads", "Downloads", Scope::Downloads),
                        ("cleanup-temp", "Temp", Scope::Temp),
                        ("cleanup-cache", "App caches", cache),
                    ]
                    .into_iter()
                    .filter(|(_, _, scope)| *scope != Scope::Folder || self.folder.is_some())
                    .map(|(id, label, scope)| {
                        button(id, label, t)
                            .when(self.source == Some(scope), |b| b.bg(rgb(t.active)))
                            .on_click(cx.listener(move |s, _, _, cx| s.scan_cleanup(scope, cx)))
                    }),
                ),
            );
        }
        if let Some(control) = &self.control {
            let p = control.snapshot();
            let status = if control.cancelled() {
                "Cancelling…".into()
            } else if self.review {
                format!("Moving to Trash · {} of {}", p.item, self.selected.len())
            } else {
                format!("Scanning · {} entries", p.item)
            };
            card = card.child(status).child(note(p.name, t).truncate());
        } else if let Some(o) = &self.outcome {
            card = card
                .child(div().text_lg().child(format!(
                    "{} moved to Trash · {}",
                    o.moved.len(),
                    view::bytes(o.bytes)
                )))
                .child(format!(
                    "{} skipped · {} not processed",
                    o.skipped.len(),
                    o.remaining
                ))
                .child(note(
                    "Logical size moved. Space may only become available after Trash is emptied.",
                    t,
                ))
                .children(
                    o.skipped
                        .iter()
                        .take(5)
                        .map(|(p, e)| note(format!("{} · {e}", p.display()), t)),
                )
                .child(
                    button("cleanup-recovery", "Open Recovery Center", t)
                        .bg(rgb(t.active))
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.ops.cleanup = None;
                            s.open_recovery(false, cx);
                        })),
                );
        } else if self.source.is_none() {
            card=card.child(note(self.folder.as_ref().map(|f|f.display().to_string()).unwrap_or_else(||"Choose a local scope outside this archive.".into()),t).truncate())
            .child(div().p_3().rounded_lg().bg(rgb(t.surface)).flex().flex_col().gap_2().text_sm()
                .child("This folder · Empty folders, temporary files 7+ days old and files at least 100 MiB unchanged for 90 days.")
                .child("Downloads · Also includes downloads unchanged for 30 days.")
                .child("Temp · Files unchanged for at least 7 days.")
                .child("App caches · Files unchanged for 30 days. Stale caches (180+ days) may belong to apps you still use."))
            .child(note("Scans are read-only. Check each suggestion before moving it to system Trash.",t));
        } else {
            if !self.review {
                let total = self
                    .report
                    .items
                    .iter()
                    .fold(0u64, |n, f| n.saturating_add(f.bytes));
                card = card.child(
                    note(
                        self.roots
                            .iter()
                            .map(|p| p.display().to_string())
                            .collect::<Vec<_>>()
                            .join(" · "),
                        t,
                    )
                    .truncate(),
                );
                if self.message.is_empty() {
                    card = card.child(format!(
                        "{} suggestions · {} logical size · {} skipped{}",
                        self.report.items.len(),
                        view::bytes(total),
                        self.report.skipped,
                        if self.report.limited {
                            " · Partial scan (limit reached)"
                        } else {
                            ""
                        }
                    ));
                }
                if !self.report.items.is_empty() {
                    let filters = std::iter::once(None).chain(
                        Kind::ALL
                            .into_iter()
                            .filter(|k| self.report.items.iter().any(|f| f.kind == *k))
                            .map(Some),
                    );
                    card = card.child(row().text_xs().children(filters.enumerate().map(
                        |(i, kind)| {
                            div()
                                .id(("cleanup-filter", i))
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .cursor_pointer()
                                .when(self.filter == kind, |b| b.bg(rgb(t.active)))
                                .hover(move |b| b.bg(rgb(t.hover)))
                                .child(kind.map_or("All", Kind::label))
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    if let Some(p) = &mut s.ops.cleanup {
                                        p.filter(kind);
                                        cx.notify();
                                    }
                                }))
                        },
                    )));
                }
            } else {
                card=card.child("Move only the items below to system Trash? This clears undo and redo history.")
                .child(note("Modified items and folders that are no longer empty will be skipped.",t));
            }
            if !self.visible.is_empty() {
                card = card.child(self.list(t, cx)).child(note(
                    self.inspect
                        .map(|i| self.report.items[i].path().display().to_string())
                        .unwrap_or_else(|| {
                            "Age is based on last modification. Click a row to inspect its path."
                                .into()
                        }),
                    t,
                ));
                let mut foot = row().text_sm().child(div().flex_1().child(format!(
                    "{} selected · {}",
                    self.selected.len(),
                    view::bytes(self.selection_size())
                )));
                if self.review {
                    foot = foot.child(
                        button("cleanup-confirm", "Move to Trash", t)
                            .bg(rgb(t.active))
                            .text_color(rgb(t.error))
                            .on_click(cx.listener(|s, _, _, cx| s.apply_cleanup(cx))),
                    );
                } else {
                    foot = foot.child(button("cleanup-select", "Select filtered", t).on_click(
                        cx.listener(|s, _, _, cx| {
                            if let Some(p) = &mut s.ops.cleanup {
                                p.selected.extend(&p.visible);
                                cx.notify();
                            }
                        }),
                    ));
                    if !self.selected.is_empty() {
                        foot = foot
                            .child(button("cleanup-none", "Clear selection", t).on_click(
                                cx.listener(|s, _, _, cx| {
                                    if let Some(p) = &mut s.ops.cleanup {
                                        p.selected.clear();
                                        cx.notify();
                                    }
                                }),
                            ))
                            .child(
                                button("cleanup-review", "Review selection", t)
                                    .bg(rgb(t.active))
                                    .on_click(cx.listener(|s, _, _, cx| {
                                        if let Some(p) = &mut s.ops.cleanup {
                                            p.review = true;
                                            p.filter(p.filter);
                                            cx.notify();
                                        }
                                    })),
                            );
                    }
                }
                card = card.child(foot);
            }
        }
        if !self.message.is_empty() {
            card = card.child(div().text_color(rgb(t.error)).child(self.message.clone()));
        }
        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x00000088))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .id("cleanup-scroll")
                    .w(px(730.))
                    .max_w(relative(0.96))
                    .max_h(relative(0.94))
                    .overflow_y_scroll()
                    .child(card),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::Workspace;
    use gpui::{Modifiers, TestAppContext};
    #[gpui::test]
    fn cleanup_requires_review_and_skips_changes(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("empty");
        std::fs::create_dir(&dir).unwrap();
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(tmp.path().to_owned(), w, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("shift-f8");
        cx.run_until_parked();
        let scan = cx.debug_bounds("cleanup-folder").unwrap().center();
        cx.simulate_click(scan, Modifiers::none());
        cx.run_until_parked();
        ws.read_with(cx, |s, _| {
            let p = s.ops.cleanup.as_ref().unwrap();
            assert!(p.selected.is_empty());
            assert_eq!(p.visible.len(), 1);
        });
        assert!(cx.debug_bounds("cleanup-confirm").is_none());
        for id in ["cleanup-0", "cleanup-review"] {
            let pos = cx.debug_bounds(id).unwrap().center();
            cx.simulate_click(pos, Modifiers::none());
            cx.run_until_parked();
        }
        assert!(cx.debug_bounds("cleanup-confirm").is_some());
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(dir.is_dir());
        assert!(cx.debug_bounds("cleanup-confirm").is_none());
        std::fs::write(dir.join("keep.txt"), "Important").unwrap();
        for id in ["cleanup-review", "cleanup-confirm"] {
            let pos = cx.debug_bounds(id).unwrap().center();
            cx.simulate_click(pos, Modifiers::none());
            cx.run_until_parked();
        }
        ws.read_with(cx, |s, _| {
            let result = s.ops.cleanup.as_ref().unwrap().outcome.as_ref().unwrap();
            assert_eq!(result.skipped.len(), 1);
            assert!(result.moved.is_empty());
        });
        assert_eq!(std::fs::read(dir.join("keep.txt")).unwrap(), b"Important");
    }
}
