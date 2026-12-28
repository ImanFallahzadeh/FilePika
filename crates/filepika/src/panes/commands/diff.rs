use super::*;
use similar::{DiffTag, TextDiff};
use std::{io::Read, time::Duration};

const LIMIT: usize = 2 * 1024 * 1024;
struct Row {
    cells: [Option<(usize, String)>; 2],
    changed: bool,
}
impl Row {
    fn styled(&self, side: usize, value: &str, binary: bool, color: u32) -> StyledText {
        let mut text = value.chars().take(512).collect::<String>();
        if text.len() < value.len() {
            text.push('…');
        }
        let Some((_, other)) = &self.cells[1 - side] else {
            return StyledText::new(text);
        };
        if !self.changed {
            return StyledText::new(text);
        }
        let style = HighlightStyle {
            background_color: Some(rgba((color << 8) | 0x60).into()),
            font_weight: Some(FontWeight::BOLD),
            ..Default::default()
        };
        let mut runs = vec![];
        if binary {
            for (i, byte) in text.split(' ').enumerate() {
                let range = i * 3..i * 3 + 2;
                if other.get(range.clone()) != Some(byte) {
                    runs.push((range, style));
                }
            }
        } else {
            // Highlight the changed span on UTF-8 boundaries, including inserted text.
            let other = other.chars().take(512).collect::<String>();
            let start: usize = text
                .chars()
                .zip(other.chars())
                .take_while(|(a, b)| a == b)
                .map(|(a, _)| a.len_utf8())
                .sum();
            let suffix: usize = text[start..]
                .chars()
                .rev()
                .zip(other[start..].chars().rev())
                .take_while(|(a, b)| a == b)
                .map(|(a, _)| a.len_utf8())
                .sum();
            let end = text.len() - suffix;
            if start < end {
                runs.push((start..end, style));
            }
        }
        StyledText::new(text).with_highlights(runs)
    }
}
struct Data {
    rows: Vec<Row>,
    starts: Vec<usize>,
    binary: bool,
    sizes: [usize; 2],
}
impl Data {
    fn load(paths: &[PathBuf; 2]) -> Result<Self, String> {
        fn read(p: &PathBuf) -> Result<Vec<u8>, String> {
            let meta = std::fs::symlink_metadata(p).map_err(|e| e.to_string())?;
            if !meta.is_file() {
                return Err("Select two regular files outside archives.".into());
            }
            let mut data = vec![];
            std::fs::File::open(p)
                .and_then(|f| f.take(LIMIT as u64 + 1).read_to_end(&mut data))
                .map_err(|e| e.to_string())?;
            if data.len() > LIMIT {
                return Err("Visual diff supports up to 2 MiB per file.".into());
            }
            Ok(data)
        }
        let a = read(&paths[0])?;
        let b = read(&paths[1])?;
        Self::build(&a, &b)
    }
    fn build(a: &[u8], b: &[u8]) -> Result<Self, String> {
        let mut rows = Vec::new();
        let text = |buf: &[u8]| !buf.contains(&0) && std::str::from_utf8(buf).is_ok();
        let binary = !text(a) || !text(b);
        if binary {
            for i in (0..a.len().max(b.len())).step_by(16) {
                let [left, right] = [a, b].map(|bytes| {
                    bytes
                        .get(i..)
                        .filter(|s| !s.is_empty())
                        .map(|s| &s[..s.len().min(16)])
                });
                rows.push(Row {
                    changed: left != right,
                    cells: [left, right].map(|s| {
                        s.map(|bytes| {
                            (i, {
                                use std::fmt::Write;
                                let mut hex = String::with_capacity(47);
                                for byte in bytes {
                                    if !hex.is_empty() {
                                        hex.push(' ');
                                    }
                                    write!(&mut hex, "{byte:02X}").unwrap();
                                }
                                hex
                            })
                        })
                    }),
                });
            }
        } else {
            let lines = |buf: &[u8]| {
                buf.iter()
                    .enumerate()
                    .filter(|&(i, &c)| c == b'\n' || (c == b'\r' && buf.get(i + 1) != Some(&b'\n')))
                    .count()
                    + usize::from(!matches!(buf.last(), None | Some(b'\r' | b'\n')))
            };
            if lines(a).max(lines(b)) > 100_000 {
                return Err("Visual diff supports up to 100,000 lines per file.".into());
            }
            let diff = TextDiff::configure()
                .timeout(Duration::from_secs(2))
                .diff_lines(
                    std::str::from_utf8(a).unwrap(),
                    std::str::from_utf8(b).unwrap(),
                );
            for op in diff.ops() {
                let ranges = [op.old_range(), op.new_range()];
                let sources = [diff.old_slices(), diff.new_slices()];
                for i in 0..ranges[0].len().max(ranges[1].len()) {
                    let cells = [0, 1].map(|side| {
                        let index = ranges[side].start + i;
                        if index >= ranges[side].end {
                            return None;
                        }
                        let raw = sources[side][index];
                        let (line, end) = if let Some(s) = raw.strip_suffix("\r\n") {
                            (s, "  CRLF")
                        } else if let Some(s) = raw.strip_suffix('\n') {
                            (s, "")
                        } else if let Some(s) = raw.strip_suffix('\r') {
                            (s, "  CR")
                        } else {
                            (raw, "  ∅")
                        };
                        Some((index + 1, format!("{}{end}", line.replace('\t', "    "))))
                    });
                    rows.push(Row {
                        cells,
                        changed: op.tag() != DiffTag::Equal,
                    });
                }
            }
        }
        let starts = rows
            .iter()
            .enumerate()
            .filter_map(|(i, row)| (row.changed && (i == 0 || !rows[i - 1].changed)).then_some(i))
            .collect();
        Ok(Self {
            rows,
            starts,
            binary,
            sizes: [a.len(), b.len()],
        })
    }
}

pub(super) struct Viewer {
    paths: [PathBuf; 2],
    token: Arc<()>,
    data: Option<Result<Data, String>>,
    scroll: UniformListScrollHandle,
    current: usize,
    selected: Option<usize>,
}

impl Workspace {
    pub(super) fn compare_selected(&mut self, cx: &mut Context<Self>) {
        self.ops.menu = None;
        let selected = |i: usize| self.panes[i].read(cx).current().selected_paths();
        let mut files = selected(self.active);
        if self.split && files.len() == 1 {
            let first = self.active & !1;
            let [mut a, b] = [first, first + 1].map(selected);
            if a.len() == 1 && b.len() == 1 {
                a.extend(b);
                files = a;
            }
        }
        if let Ok(paths) = files.try_into() {
            self.open_diff(paths, cx);
        } else {
            self.ops.failed = true;
            self.ops.status = "Select two files or one file in each pane of a row.".into();
            cx.notify();
        }
    }
    pub(super) fn open_diff(&mut self, paths: [PathBuf; 2], cx: &mut Context<Self>) {
        let token = Arc::new(());
        let archived = paths.iter().any(|p| archive_source(p, cx).is_some());
        self.ops.diff = Some(Viewer {
            paths: paths.clone(),
            token: token.clone(),
            scroll: UniformListScrollHandle::new(),
            data: archived.then(|| Err("Extract files before comparing them.".into())),
            current: 0,
            selected: None,
        });
        cx.notify();
        if archived {
            return;
        }
        let task = cx.background_spawn(async move { Data::load(&paths) });
        cx.spawn(async move |this, cx| {
            let data = task.await;
            let _ = this.update(cx, |s, cx| {
                if let Some(v) = &mut s.ops.diff
                    && Arc::ptr_eq(&v.token, &token)
                {
                    v.data = Some(data);
                    v.jump(0);
                    cx.notify();
                }
            });
        })
        .detach();
    }
    pub(super) fn diff_action(&mut self, action: &str, cx: &mut Context<Self>) {
        let Some(v) = &mut self.ops.diff else { return };
        match action {
            "escape" => self.ops.diff = None,
            "next" | "down" => v.jump(1),
            "prev" | "up" => v.jump(-1),
            "swap" => {
                let [a, b] = v.paths.clone();
                self.open_diff([b, a], cx);
            }
            _ => return,
        }
        cx.notify();
    }
}
impl Viewer {
    fn jump(&mut self, dir: isize) {
        if let Some(Ok(d)) = &self.data
            && !d.starts.is_empty()
        {
            self.current =
                (self.current as isize + dir).rem_euclid(d.starts.len() as isize) as usize;
            let line = d.starts[self.current];
            self.selected = Some(line);
            self.scroll.scroll_to_item(line, ScrollStrategy::Center);
        }
    }
    pub(super) fn card(&self, nested: bool, t: Palette, cx: &mut Context<Workspace>) -> Div {
        let mut header = div()
            .flex()
            .items_center()
            .gap_1()
            .child(div().text_lg().flex_1().child("Visual diff"));
        for (action, label) in [
            ("prev", "↑ Previous"),
            ("next", "↓ Next"),
            ("swap", "Swap"),
            ("escape", if nested { "Back" } else { "Close" }),
        ] {
            header = header.child(
                button(action, label, t)
                    .bg(rgb(t.surface))
                    .on_click(cx.listener(move |s, _, _, cx| s.diff_action(action, cx))),
            );
        }
        let mut card = div()
            .flex()
            .flex_col()
            .w(relative(0.94))
            .h(relative(0.9))
            .rounded_xl()
            .bg(rgb(t.canvas))
            .p_4()
            .gap_2()
            .child(header)
            .child(
                div()
                    .flex()
                    .gap_2()
                    .children(self.paths.iter().enumerate().map(|(i, p)| {
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(rgb(if i == 0 { t.error } else { t.mint }))
                            .child(format!(
                                "{}   {}",
                                if i == 0 { "−" } else { "+" },
                                p.display()
                            ))
                    })),
            );
        match &self.data {
            None => card = card.child("Comparing files…"),
            Some(Err(e)) => card = card.child(div().text_color(rgb(t.error)).child(e.clone())),
            Some(Ok(d)) => {
                let status = if d.starts.is_empty() {
                    "Identical files".into()
                } else {
                    format!("Change {} of {}", self.current + 1, d.starts.len())
                };
                let mode = if d.binary {
                    "Hex · byte offsets"
                } else {
                    "Text · ∅ means no final newline"
                };
                card = card.child(div().text_xs().text_color(rgb(t.muted)).child(format!(
                    "{status}    ·    {mode}    ·    {} / {}    ·    Select a row for details",
                    crate::view::bytes(d.sizes[0] as u64),
                    crate::view::bytes(d.sizes[1] as u64)
                )));
                if !d.rows.is_empty() {
                    let rows = cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                        let Some(v) = s.ops.diff.as_ref() else {
                            return vec![];
                        };
                        let Some(Ok(data)) = &v.data else {
                            return vec![];
                        };
                        range
                            .filter_map(|i| {
                                let row = data.rows.get(i)?;
                                let mut line = div()
                                    .id(("diff-line", i))
                                    .flex()
                                    .w_full()
                                    .h(px(24.))
                                    .text_xs()
                                    .cursor_pointer()
                                    .bg(rgb(if v.selected == Some(i) {
                                        t.active
                                    } else {
                                        t.surface
                                    }))
                                    .on_click(cx.listener(move |s, _, _, cx| {
                                        if let Some(v) = &mut s.ops.diff {
                                            v.selected = Some(i);
                                            if let Some(Ok(d)) = &v.data {
                                                v.current = d
                                                    .starts
                                                    .partition_point(|&start| start <= i)
                                                    .saturating_sub(1);
                                            }
                                            cx.notify();
                                        }
                                    }));
                                for (side, cell) in row.cells.iter().enumerate() {
                                    let color = if side == 0 { t.error } else { t.mint };
                                    let mut col = div()
                                        .flex()
                                        .flex_1()
                                        .min_w_0()
                                        .h_full()
                                        .items_center()
                                        .gap_2()
                                        .border_l_1()
                                        .border_color(rgb(t.line));
                                    if let Some((n, value)) = cell {
                                        col = col
                                            .when(row.changed, |c| c.bg(rgba((color << 8) | 0x20)))
                                            .child(
                                                div()
                                                    .w(px(70.))
                                                    .text_right()
                                                    .text_color(rgb(if row.changed {
                                                        color
                                                    } else {
                                                        t.muted
                                                    }))
                                                    .child(format!(
                                                        "{} {}",
                                                        if !row.changed {
                                                            " "
                                                        } else if side == 0 {
                                                            "−"
                                                        } else {
                                                            "+"
                                                        },
                                                        if data.binary {
                                                            format!("{n:06X}")
                                                        } else {
                                                            n.to_string()
                                                        }
                                                    )),
                                            )
                                            .child(div().flex_1().truncate().child(row.styled(
                                                side,
                                                value,
                                                data.binary,
                                                color,
                                            )));
                                    }
                                    line = line.child(col);
                                }
                                Some(line)
                            })
                            .collect::<Vec<_>>()
                    });
                    card = card.child(
                        uniform_list("visual-diff-lines", d.rows.len(), rows)
                            .track_scroll(&self.scroll)
                            .flex_1()
                            .min_h_0()
                            .w_full(),
                    );
                    if let Some(i) = self.selected
                        && let Some(row) = d.rows.get(i)
                    {
                        let mut details = div()
                            .id(("diff-detail", i))
                            .max_h(px(110.))
                            .overflow_y_scroll()
                            .text_xs()
                            .p_2()
                            .bg(rgb(t.surface));
                        for (side, cell) in row.cells.iter().enumerate() {
                            if let Some((_, line)) = cell {
                                let mut value = line.chars().take(4096).collect::<String>();
                                if value.len() < line.len() {
                                    value.push_str("… [truncated]");
                                }
                                details = details.child(
                                    div()
                                        .text_color(rgb(if side == 0 { t.error } else { t.mint }))
                                        .child(format!(
                                            "{}  {value}",
                                            if side == 0 { "Left" } else { "Right" }
                                        )),
                                );
                            }
                        }
                        card = card.child(details);
                    }
                }
            }
        }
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
    use super::{Data, Workspace};
    use gpui::TestAppContext;

    #[test]
    fn aligns_edits_and_preserves_line_endings() {
        let d = Data::build(b"A\nB\nC\nD\n", b"A\nZ\nY\nC\nD").unwrap();
        assert_eq!(d.starts, [1, 4]);
        assert!(d.rows[2].cells[0].is_none());
        assert_eq!(d.rows[3].cells[0].as_ref().unwrap().0, 3);
        assert_eq!(d.rows[3].cells[1].as_ref().unwrap().0, 4);
        assert!(!d.binary);
        assert_eq!(Data::build(b"hello\r\n", b"hello\n").unwrap().starts, [0]);
        assert!(Data::build(b"", b"").unwrap().starts.is_empty());
        assert!(Data::build(b"x", b"x").unwrap().starts.is_empty());
    }
    #[test]
    fn binary_offsets_and_missing_tail() {
        let a = [0u8; 32];
        let b = [0u8; 17];
        let data = Data::build(&a, &b).unwrap();
        assert!(data.binary);
        assert_eq!(data.starts, [1]);
        assert_eq!(data.rows[1].cells[1], Some((16, "00".to_owned())));
        assert!(Data::build(&[0xff], b"x").unwrap().binary);
    }
    #[gpui::test]
    fn visual_diff_shortcut_and_navigation(cx: &mut TestAppContext) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a"), "1\n2\n3\n").unwrap();
        std::fs::write(dir.path().join("b"), "a\n2\nb\n").unwrap();
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(dir.path().into(), w, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("ctrl-a shift-f7");
        cx.run_until_parked();
        cx.simulate_keystrokes("down");
        cx.run_until_parked();
        ws.read_with(cx, |s, _| {
            assert_eq!(s.ops.diff.as_ref().unwrap().selected, Some(2))
        });
        cx.simulate_keystrokes("down");
        cx.run_until_parked();
        ws.read_with(cx, |s, _| {
            assert_eq!(s.ops.diff.as_ref().unwrap().selected, Some(0))
        });
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        ws.read_with(cx, |s, _| assert!(s.ops.diff.is_none()));
    }
}
