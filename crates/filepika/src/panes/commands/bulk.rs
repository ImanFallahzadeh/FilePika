use super::*;
use filepika_core::operations::rename_target;
use std::collections::HashSet;

type Plan = Result<Vec<Operation>, String>;

pub(super) struct Dialog {
    sources: Vec<(PathBuf, bool)>,
    pattern: Prompt,
    find: Prompt,
    replacement: Prompt,
    mode: Mode,
    second: bool,
    plan: Plan,
}

fn expand(pattern: &str, stem: &str, index: usize) -> Result<String, String> {
    let mut rest = pattern;
    let mut name = String::new();
    while let Some(pos) = rest.find(['{', '}']) {
        name.push_str(&rest[..pos]);
        let (token, tail) = rest[pos..]
            .strip_prefix('{')
            .and_then(|s| s.split_once('}'))
            .ok_or("Check the braces in the pattern")?;
        if token == "name" {
            name.push_str(stem);
        } else if !token.is_empty() && token.bytes().all(|b| b.is_ascii_digit()) {
            let n = token
                .parse::<usize>()
                .ok()
                .and_then(|n| n.checked_add(index))
                .ok_or("Starting number is too large")?;
            name.push_str(&format!("{n:0width$}", width = token.len()));
        } else {
            return Err("Use {name} or a starting number like {001}".into());
        }
        rest = tail;
    }
    name.push_str(rest);
    if name.trim().is_empty() {
        return Err("Enter a name pattern".into());
    }
    Ok(name)
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Pattern,
    Literal,
    Regex,
}

fn plan(sources: &[(PathBuf, bool)], pattern: &str) -> Plan {
    build_plan(sources, Mode::Pattern, pattern, "")
}

fn build_plan(sources: &[(PathBuf, bool)], mode: Mode, pattern: &str, replacement: &str) -> Plan {
    if mode != Mode::Pattern && pattern.is_empty() {
        return Err("Enter text to find".into());
    }
    if replacement.len() > 1024 {
        return Err("Replacement is too long".into());
    }
    if pattern.len() > 1024 {
        return Err("Name pattern is too long".into());
    }
    let regex = if mode == Mode::Regex {
        Some(
            regex::RegexBuilder::new(pattern)
                .size_limit(1 << 20)
                .build()
                .map_err(|e| e.to_string())?,
        )
    } else {
        None
    };
    let mut jobs = Vec::new();
    let mut targets = HashSet::new();
    for (index, (source, folder)) in sources.iter().enumerate() {
        let original = source
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or("Unsupported filename encoding")?;
        let stem = if *folder {
            original
        } else {
            source
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or(original)
        };
        let mut name = match &regex {
            Some(re) => re.replace_all(stem, replacement).into_owned(),
            None if mode == Mode::Literal => stem.replace(pattern, replacement),
            None => expand(pattern, stem, index)?,
        };
        if name.trim().is_empty() || name.len() > 4096 {
            return Err("Invalid or oversized result".into());
        }
        name.push_str(&original[stem.len()..]);
        let target = rename_target(source, &name).map_err(|e| e.to_string())?;
        if !targets.insert((source.parent(), name.to_lowercase())) {
            return Err(format!("Duplicate destination: {name}"));
        }
        if target != *source {
            jobs.push(Operation::Rename {
                source: source.clone(),
                name,
            });
        }
    }
    if jobs.is_empty() {
        return Err("No names would change".into());
    }
    Ok(jobs)
}

impl Dialog {
    fn refresh(&mut self) {
        self.plan = match self.mode {
            Mode::Pattern => plan(&self.sources, &self.pattern.text),
            mode => build_plan(&self.sources, mode, &self.find.text, &self.replacement.text),
        }
    }

    pub(super) fn new(entries: Vec<&filepika_core::Entry>) -> Self {
        let sources: Vec<_> = entries
            .into_iter()
            .map(|e| (e.path.clone(), e.folder))
            .collect();
        let pattern = field("{name}-{01}".into());
        let plan = plan(&sources, &pattern.text);
        Self {
            sources,
            pattern,
            find: field(String::new()),
            replacement: field(String::new()),
            mode: Mode::Pattern,
            second: false,
            plan,
        }
    }
}

impl Workspace {
    fn apply_bulk(&mut self, cx: &mut Context<Self>) {
        if self.ops.running.is_some() || !self.ops.bulk.as_ref().is_some_and(|d| d.plan.is_ok()) {
            return;
        }
        let jobs = self.ops.bulk.take().unwrap().plan.unwrap();
        self.start(jobs, false, cx);
    }

    pub(super) fn bulk_key(&mut self, k: &Keystroke, cx: &mut Context<Self>) {
        cx.stop_propagation();
        match k.key.as_str() {
            "escape" => self.ops.bulk = None,
            "enter" => self.apply_bulk(cx),
            _ => {
                let d = self.ops.bulk.as_mut().unwrap();
                if d.mode == Mode::Pattern {
                    d.pattern.edit(k, cx);
                } else if k.key == "tab" {
                    d.second = !d.second;
                } else if d.second {
                    d.replacement.edit(k, cx);
                } else {
                    d.find.edit(k, cx);
                }
                d.refresh();
            }
        }
        cx.notify();
    }

    pub(super) fn bulk_dialog(&self, t: Palette, cx: &mut Context<Self>) -> Option<Div> {
        let d = self.ops.bulk.as_ref()?;
        let mut preview = div()
            .id("bulk-preview")
            .h(px(162.))
            .overflow_y_scroll()
            .text_sm();
        let mut apply = button("bulk-apply", "Rename", t);
        match &d.plan {
            Ok(jobs) => {
                preview = preview.child(div().text_color(rgb(t.muted)).child(format!(
                    "Showing {} of {} changes",
                    jobs.len().min(100),
                    jobs.len()
                )));
                for job in jobs.iter().take(100) {
                    if let Operation::Rename { source, name } = job {
                        preview = preview.child(
                            div()
                                .flex()
                                .gap_2()
                                .py_1()
                                .child(
                                    div()
                                        .w(px(250.))
                                        .truncate()
                                        .child(source.file_name()?.to_string_lossy().into_owned()),
                                )
                                .child("→")
                                .child(
                                    div()
                                        .flex_1()
                                        .truncate()
                                        .text_color(rgb(t.accent))
                                        .child(name.clone()),
                                ),
                        );
                    }
                }
                apply = apply
                    .text_color(rgb(t.accent))
                    .on_click(cx.listener(|s, _, _, cx| s.apply_bulk(cx)));
            }
            Err(e) => {
                preview = preview.child(div().text_color(rgb(t.error)).child(e.clone()));
                apply = apply.opacity(0.45).cursor_default();
            }
        }
        let modes = div().flex().gap_1().text_sm().children(
            [
                ("bulk-pattern", "Pattern", Mode::Pattern),
                ("bulk-literal", "Replace", Mode::Literal),
                ("bulk-regex", "Regex", Mode::Regex),
            ]
            .into_iter()
            .map(|(id, label, mode)| {
                button(id, label, t)
                    .when(mode == d.mode, |s| s.bg(rgb(t.active)))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        let d = s.ops.bulk.as_mut().unwrap();
                        d.mode = mode;
                        d.second = false;
                        d.refresh();
                        cx.notify();
                    }))
            }),
        );
        let mut fields = div().flex().gap_2();
        if d.mode == Mode::Pattern {
            fields = fields.child(div().flex_1().min_w_0().child(d.pattern.input(t)));
        } else {
            for (second, label, input) in [
                (false, "Find", &d.find),
                (true, "Replace with", &d.replacement),
            ] {
                fields = fields.child(
                    div()
                        .id(label)
                        .flex_1()
                        .min_w_0()
                        .text_xs()
                        .cursor_pointer()
                        .when(d.second != second, |s| s.opacity(0.6))
                        .child(label)
                        .child(input.input(t))
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.ops.bulk.as_mut().unwrap().second = second;
                            cx.notify()
                        })),
                );
            }
        }
        let card = div()
            .flex()
            .flex_col()
            .gap_3()
            .bg(rgb(t.canvas))
            .border_1()
            .border_color(rgb(t.line))
            .shadow_lg()
            .rounded_xl()
            .w(px(600.))
            .p_5()
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::BOLD)
                    .child(format!("Bulk rename · {} selected", d.sources.len())),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(t.muted))
                    .child(match d.mode {
                        Mode::Pattern => {
                            "{name} keeps the name · {01} starts at 01 · Extensions stay unchanged"
                        }
                        Mode::Literal => {
                            "Case-sensitive · Tab switches fields · Extensions stay unchanged"
                        }
                        Mode::Regex => {
                            "Use $1 for a capture · Tab switches fields · Extensions stay unchanged"
                        }
                    }),
            )
            .child(modes)
            .child(fields)
            .child(preview)
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(button("bulk-cancel", "Cancel", t).on_click(cx.listener(
                        |s, _, _, cx| {
                            s.ops.bulk = None;
                            cx.notify()
                        },
                    )))
                    .child(apply),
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
    use super::{Operation, Workspace, plan};
    use gpui::TestAppContext;
    use std::fs;

    #[test]
    fn pattern_preserves_suffixes_and_detects_collisions() {
        let sources = [
            ("trip.2026".into(), true),
            ("log.tar.gz".into(), false),
            (".env".into(), false),
            ("{01}.txt".into(), false),
        ];
        let jobs = plan(&sources, "{009}-{name}").unwrap();
        for (job, expected) in jobs.iter().zip([
            "009-trip.2026",
            "010-log.tar.gz",
            "011-.env",
            "012-{01}.txt",
        ]) {
            assert!(matches!(job,Operation::Rename{name,..} if name==expected));
        }
        for pattern in ["same", "../{name}", "{bad}", "{name}", "{01", ""] {
            assert!(plan(&sources, pattern).is_err(), "{pattern}");
        }
    }

    #[test]
    fn replace_and_capture_preserve_extensions() {
        use super::{Mode, build_plan};
        let sources = [("img_42.png".into(), false), ("img_43.png".into(), false)];
        let jobs = build_plan(&sources, Mode::Regex, r"img_(\d+)", "pic-$1").unwrap();
        assert!(matches!(&jobs[0],Operation::Rename{name,..} if name=="pic-42.png"));
        let jobs = build_plan(&sources, Mode::Literal, "img", "$1").unwrap();
        assert!(matches!(&jobs[1],Operation::Rename{name,..} if name=="$1_43.png"));
        for pattern in ["", "[", r"\d+", "missing"] {
            assert!(build_plan(&sources, Mode::Regex, pattern, "").is_err());
        }
        assert!(build_plan(&sources, Mode::Literal, "img", "../").is_err());
    }

    #[gpui::test]
    fn replace_dialog_and_tagged_undo(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        for file in ["a1.txt", "a2.txt"] {
            fs::write(root.join(file), "content").unwrap();
        }
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(root.to_owned(), w, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("ctrl-a ctrl-shift-g x enter f2");
        cx.run_until_parked();
        let point = cx.debug_bounds("bulk-literal").unwrap().center();
        cx.simulate_click(point, gpui::Modifiers::none());
        cx.simulate_keystrokes("a tab b enter");
        cx.run_until_parked();
        for name in ["b1.txt", "a1.txt"] {
            assert!(root.join(name).exists());
            ws.read_with(cx, |_, cx| {
                assert!(
                    cx.global::<super::Library>().tags[0]
                        .paths
                        .contains(&root.join(name))
                )
            });
            if name == "b1.txt" {
                cx.simulate_keystrokes("ctrl-z");
                cx.run_until_parked();
            }
        }
    }

    #[gpui::test]
    fn bulk_cancel_apply_undo_redo(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir(root.join("a")).unwrap();
        fs::write(root.join("b.txt"), "file").unwrap();
        let (_ws, cx) = cx.add_window_view(|w, cx| Workspace::new(root.to_owned(), w, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("ctrl-a f2 escape");
        cx.run_until_parked();
        assert!(root.join("a").exists());
        cx.simulate_keystrokes("f2 enter");
        cx.run_until_parked();
        assert!(root.join("a-01").is_dir());
        assert!(root.join("b-02.txt").is_file());
        cx.simulate_keystrokes("ctrl-z");
        cx.run_until_parked();
        assert!(root.join("a").is_dir());
        assert!(root.join("b.txt").is_file());
        cx.simulate_keystrokes("ctrl-y");
        cx.run_until_parked();
        assert!(root.join("a-01").is_dir());
        assert_eq!(fs::read_to_string(root.join("b-02.txt")).unwrap(), "file");
    }

    #[gpui::test]
    fn occupied_second_target_stops_entire_batch(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        for name in ["a", "b", "b-02"] {
            fs::write(root.join(name), name).unwrap();
        }
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(root.to_owned(), w, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("ctrl-a f2 enter");
        cx.run_until_parked();
        ws.read_with(cx, |s, _| assert!(s.ops.failed));
        for name in ["a", "b", "b-02"] {
            assert_eq!(fs::read_to_string(root.join(name)).unwrap(), name);
        }
    }
}
