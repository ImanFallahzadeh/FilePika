use super::*;
use filepika_core::operations::analysis::{Report, scan};

pub(super) struct Dialog {
    mode: Mode,
    root: PathBuf,
    folder: usize,
    control: Option<Arc<Control>>,
    result: Option<Result<Report, String>>,
}

impl Dialog {
    fn report(&self) -> Option<&Report> {
        self.result.as_ref()?.as_ref().ok()
    }

    fn row(&self, index: usize) -> Option<(usize, String, String)> {
        let report = self.report()?;
        let (id, label) = match self.mode {
            Mode::Duplicates => {
                let &(group, id) = report.matches.get(index)?;
                (id, format!("Group {group}"))
            }
            Mode::Usage => {
                let parent = &report.entries[self.folder];
                let id = *parent.children.as_ref()?.get(index)?;
                let percent = report.entries[id].bytes as f64 * 100. / parent.bytes.max(1) as f64;
                (id, format!("{percent:.1}%"))
            }
        };
        let entry = &report.entries[id];
        let path = if self.mode == Mode::Duplicates {
            entry
                .path
                .strip_prefix(&self.root)
                .ok()?
                .display()
                .to_string()
        } else {
            let name = entry.path.file_name()?.to_string_lossy();
            if entry.children.is_some() {
                format!("{name}/")
            } else {
                name.into_owned()
            }
        };
        Some((id, label, path))
    }
}

#[derive(Clone, Copy)]
struct Rect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

// Split along the longer axis at the nearest half of the remaining bytes.
fn layout(items: &[(Option<usize>, u64)], area: Rect, out: &mut Vec<(Option<usize>, Rect)>) {
    if items.len() == 1 {
        out.push((items[0].0, area));
        return;
    }
    let total = items.iter().map(|(_, size)| *size as f64).sum::<f64>();
    let mut sum = items[0].1 as f64;
    let mut split = 1;
    while split + 1 < items.len() {
        let next = sum + items[split].1 as f64;
        if (next - total / 2.).abs() >= (sum - total / 2.).abs() {
            break;
        }
        split += 1;
        sum = next;
    }
    let ratio = (sum / total) as f32;
    let (a, b) = if area.w >= area.h {
        let w = area.w * ratio;
        (
            Rect { w, ..area },
            Rect {
                x: area.x + w,
                w: area.w - w,
                ..area
            },
        )
    } else {
        let h = area.h * ratio;
        (
            Rect { h, ..area },
            Rect {
                y: area.y + h,
                h: area.h - h,
                ..area
            },
        )
    };
    layout(&items[..split], a, out);
    layout(&items[split..], b, out);
}

fn treemap(report: &Report, folder: usize, t: Palette, cx: &mut Context<Workspace>) -> Div {
    let parent = &report.entries[folder];
    let mut items = Vec::new();
    let mut remaining = parent.bytes;
    for &id in parent
        .children
        .as_deref()
        .unwrap_or_default()
        .iter()
        .take(12)
    {
        let size = report.entries[id].bytes;
        if size == 0 {
            break;
        }
        remaining = remaining.saturating_sub(size);
        items.push((Some(id), size));
    }
    if remaining > 0 {
        items.push((None, remaining));
    }
    let mut map = div()
        .relative()
        .w(px(610.))
        .h(px(96.))
        .overflow_hidden()
        .rounded_md();
    if items.is_empty() {
        return map.child("No file data in this folder.");
    }
    let mut tiles = vec![];
    layout(
        &items,
        Rect {
            x: 0.,
            y: 0.,
            w: 610.,
            h: 96.,
        },
        &mut tiles,
    );
    let colors = [t.blue, t.purple, t.mint, t.accent];
    for (index, (id, r)) in tiles.into_iter().enumerate() {
        let color = colors[index % colors.len()];
        let label = id
            .and_then(|i| report.entries[i].path.file_name())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Other".into());
        let mut tile = div()
            .id(("usage-tile", index))
            .absolute()
            .left(px(r.x))
            .top(px(r.y))
            .w(px(r.w))
            .h(px(r.h))
            .border_1()
            .border_color(rgb(t.canvas))
            .overflow_hidden()
            .bg(rgba((color << 8) | 0x44))
            .flex()
            .items_center()
            .text_xs();
        if r.w > 38. && r.h > 18. {
            tile = tile.child(div().px_1().truncate().child(label));
        }
        if let Some(i) = id {
            tile = tile
                .cursor_pointer()
                .hover(move |e| e.bg(rgba((color << 8) | 0x88)))
                .on_click(cx.listener(move |s, _, _, cx| s.inspect_entry(i, cx)));
        }
        map = map.child(tile);
    }
    map
}

impl Workspace {
    pub(super) fn close_analysis(&mut self, cx: &mut Context<Self>) {
        if let Some(control) = self.ops.analysis.take().and_then(|d| d.control) {
            control.cancel();
        }
        cx.notify();
    }

    pub(super) fn analyze(&mut self, mode: Mode, cx: &mut Context<Self>) {
        if self.ops.running.is_some() {
            return;
        }
        self.close_analysis(cx);
        let root = self.panes[self.active]
            .read(cx)
            .current()
            .history
            .current()
            .to_owned();
        let archive = archive_source(&root, cx).is_some();
        let control = Arc::new(Control::default());
        self.ops.analysis = Some(Dialog {
            mode,
            folder: 0,
            root: root.clone(),
            control: (!archive).then(|| control.clone()),
            result: archive.then(|| Err("Choose a folder outside an archive.".into())),
        });
        if archive {
            return;
        }
        Self::poll_progress(&control, cx);
        let worker = control.clone();
        let task = cx
            .background_spawn(async move { scan(&root, mode, &worker).map_err(|e| e.to_string()) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |s, cx| {
                if let Some(d) = &mut s.ops.analysis
                    && d.control
                        .as_ref()
                        .is_some_and(|active| Arc::ptr_eq(&control, active))
                {
                    d.control = None;
                    d.result = Some(result);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn analysis_up(&mut self, cx: &mut Context<Self>) {
        if let Some(d) = &mut self.ops.analysis
            && let Some(parent) = d.report().and_then(|r| r.entries[d.folder].parent)
        {
            d.folder = parent;
            cx.notify();
        }
    }

    fn inspect_entry(&mut self, id: usize, cx: &mut Context<Self>) {
        let Some(d) = &mut self.ops.analysis else {
            return;
        };
        let Some(entry) = d.report().and_then(|r| r.entries.get(id)) else {
            return;
        };
        if entry.children.is_some() {
            d.folder = id;
            cx.notify();
        } else {
            cx.reveal_path(&entry.path);
        }
    }

    pub(super) fn analysis_card(&self, t: Palette, cx: &mut Context<Self>) -> Option<Div> {
        let d = self.ops.analysis.as_ref()?;
        let mode = d.mode;
        let usage = mode == Mode::Usage;
        let title = if usage {
            "Disk Usage Analyzer"
        } else {
            "Duplicate File Finder"
        };
        let mut head = div().flex().items_center().gap_1().child(
            div()
                .flex_1()
                .text_lg()
                .font_weight(FontWeight::BOLD)
                .child(title),
        );
        if d.folder != 0 {
            head = head.child(
                button("usage-up", "Up", t).on_click(cx.listener(|s, _, _, cx| s.analysis_up(cx))),
            );
        }
        if d.result.is_some() {
            head = head
                .child(
                    button("analysis-cleanup", "Smart Cleanup", t).on_click(cx.listener(
                        |s, _, _, cx| {
                            s.close_analysis(cx);
                            s.open_cleanup(cx);
                        },
                    )),
                )
                .child(
                    button(
                        "analysis-switch",
                        if usage { "Duplicates" } else { "Disk usage" },
                        t,
                    )
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.analyze(if usage { Mode::Duplicates } else { Mode::Usage }, cx)
                    })),
                )
                .child(
                    button("analysis-rescan", "Rescan", t)
                        .on_click(cx.listener(move |s, _, _, cx| s.analyze(mode, cx))),
                );
        }
        head = head.child(
            button(
                "analysis-close",
                if d.result.is_some() {
                    "Close"
                } else {
                    "Cancel"
                },
                t,
            )
            .on_click(cx.listener(|s, _, _, cx| s.close_analysis(cx))),
        );
        let path = d.report().map_or(&d.root, |r| &r.entries[d.folder].path);
        let mut card = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_4()
            .w(px(646.))
            .rounded_xl()
            .shadow_lg()
            .bg(rgb(t.canvas))
            .border_1()
            .border_color(rgb(t.line))
            .child(head)
            .child(
                div()
                    .text_xs()
                    .truncate()
                    .text_color(rgb(t.muted))
                    .child(path.display().to_string()),
            );
        match &d.result {
            None => {
                let progress = d.control.as_ref()?.snapshot();
                let status = if progress.size > 0 {
                    format!(
                        "Checking contents · {} of {}",
                        view::bytes(progress.bytes),
                        view::bytes(progress.size)
                    )
                } else {
                    format!("Scanning folders · {} files found", progress.item)
                };
                card = card.child(status).child(
                    div()
                        .text_xs()
                        .text_color(rgb(t.muted))
                        .truncate()
                        .child(progress.name),
                );
            }
            Some(Err(error)) => {
                card = card.child(div().text_color(rgb(t.error)).child(error.clone()))
            }
            Some(Ok(r)) => {
                let folder = &r.entries[d.folder];
                let (count, summary, hint) = if usage {
                    let n = folder.children.as_ref()?.len();
                    (
                        n,
                        format!(
                            "{} logical size   ·   {n} items   ·   {} skipped in scan",
                            view::bytes(folder.bytes),
                            r.skipped
                        ),
                        "Click a folder to explore or a file to reveal it. Backspace goes up.",
                    )
                } else {
                    (
                        r.matches.len(),
                        format!(
                            "{} groups   ·   {} matching paths   ·   {} files scanned   ·   {} skipped",
                            r.groups,
                            r.matches.len(),
                            r.files,
                            r.skipped
                        ),
                        "Click to reveal a file. Hard links can share storage. Empty files are excluded.",
                    )
                };
                card = card.child(div().text_sm().text_color(rgb(t.accent)).child(summary));
                if count == 0 {
                    card = card.child(if usage {
                        "No items to show."
                    } else {
                        "No duplicate files found."
                    });
                } else {
                    if usage {
                        card = card.child(treemap(r, d.folder, t, cx));
                    }
                    let rows = cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                        let Some(d) = &s.ops.analysis else {
                            return vec![];
                        };
                        range
                            .filter_map(|index| {
                                let (id, label, path) = d.row(index)?;
                                let size = view::bytes(d.report()?.entries[id].bytes);
                                Some(
                                    div()
                                        .id(("analysis-row", id))
                                        .debug_selector(move || format!("analysis-{index}"))
                                        .flex()
                                        .h(px(27.))
                                        .items_center()
                                        .gap_2()
                                        .text_sm()
                                        .cursor_pointer()
                                        .hover(move |e| e.bg(rgb(t.hover)))
                                        .child(
                                            div().w(px(88.)).text_color(rgb(t.accent)).child(label),
                                        )
                                        .child(div().flex_1().truncate().child(path))
                                        .child(div().text_color(rgb(t.muted)).child(size))
                                        .on_click(
                                            cx.listener(move |s, _, _, cx| s.inspect_entry(id, cx)),
                                        ),
                                )
                            })
                            .collect::<Vec<_>>()
                    });
                    card = card.child(
                        uniform_list(("analysis-list", d.folder), count, rows)
                            .h(px(if usage { 135. } else { 216. }))
                            .w_full()
                            .bg(rgb(t.surface)),
                    );
                }
                card = card.child(div().text_xs().text_color(rgb(t.muted)).child(hint));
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
                .child(card),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Mode, Rect, Workspace, layout};
    use gpui::{Modifiers, TestAppContext, px, size};
    use std::fs;

    #[test]
    fn rectangles_are_proportional_and_do_not_overlap() {
        let mut tiles = vec![];
        layout(
            &[(Some(0), 60), (Some(1), 25), (None, 15)],
            Rect {
                x: 0.,
                y: 0.,
                w: 100.,
                h: 100.,
            },
            &mut tiles,
        );
        assert_eq!(tiles.len(), 3);
        for (i, area) in [6000., 2500., 1500.].into_iter().enumerate() {
            let a = tiles[i].1;
            assert!((a.w * a.h - area).abs() < 0.01);
            for (_, b) in &tiles[..i] {
                assert!(
                    a.x >= b.x + b.w || b.x >= a.x + a.w || a.y >= b.y + b.h || b.y >= a.y + a.h
                );
            }
        }
    }

    #[gpui::test]
    fn scan_switch_drill_down_and_cancel(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir(root.join("dir")).unwrap();
        fs::write(root.join("dir/copy"), "abc").unwrap();
        fs::write(root.join("dir/other"), "abcd").unwrap();
        fs::write(root.join("file"), "abc").unwrap();
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(root.to_owned(), w, cx));
        cx.simulate_resize(size(px(720.), px(460.)));
        cx.run_until_parked();
        cx.simulate_keystrokes("f8");
        cx.run_until_parked();
        ws.read_with(cx, |s, _| {
            assert_eq!(s.ops.analysis.as_ref().unwrap().report().unwrap().groups, 1)
        });
        let switch = cx.debug_bounds("analysis-switch").unwrap().center();
        cx.simulate_click(switch, Modifiers::none());
        cx.run_until_parked();
        let folder = cx.debug_bounds("analysis-0").unwrap().center();
        cx.simulate_click(folder, Modifiers::none());
        cx.run_until_parked();
        ws.read_with(cx, |s, _| {
            let d = s.ops.analysis.as_ref().unwrap();
            assert!(d.mode == Mode::Usage);
            assert_eq!(d.report().unwrap().entries[d.folder].bytes, 7);
        });
        cx.simulate_keystrokes("backspace");
        cx.run_until_parked();
        ws.read_with(cx, |s, _| {
            assert_eq!(s.ops.analysis.as_ref().unwrap().folder, 0)
        });
        cx.simulate_keystrokes("escape f9 escape");
        cx.run_until_parked();
        ws.read_with(cx, |s, _| assert!(s.ops.analysis.is_none()));
        assert_eq!(fs::read_to_string(root.join("file")).unwrap(), "abc");
    }
}
