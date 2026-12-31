use super::*;
use filepika_core::operations::parts;

pub(super) struct Dialog {
    path: PathBuf,
    merge: bool,
    value: Prompt,
    error: String,
}
pub(super) fn manifest(path: &std::path::Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("fpsplit"))
}
impl Workspace {
    pub(super) fn open_parts(&mut self, cx: &mut Context<Self>) {
        let paths = self.panes[self.active].read(cx).current().selected_paths();
        let [path] = paths.as_slice() else { return };
        if self.ops.running.is_some() || archive_source(path, cx).is_some() {
            return;
        }
        let merge = manifest(path);
        let initial = if merge {
            path.parent()
                .and_then(|p| p.file_name())
                .and_then(|s| s.to_str())
                .and_then(|s| s.strip_suffix(".parts"))
                .unwrap_or("restored.bin")
        } else {
            "100"
        };
        self.ops.parts = Some(Dialog {
            path: path.clone(),
            merge,
            value: field(initial.into()),
            error: String::new(),
        });
        cx.notify();
    }
    pub(super) fn parts_key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) {
        cx.stop_propagation();
        match e.keystroke.key.as_str() {
            "escape" => self.ops.parts = None,
            "enter" if !e.is_held => self.run_parts(cx),
            _ => self
                .ops
                .parts
                .as_mut()
                .unwrap()
                .value
                .edit(&e.keystroke, cx),
        }
        cx.notify();
    }
    fn run_parts(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.ops.parts.as_mut() else {
            return;
        };
        let name = d.value.text.clone();
        let size = if d.merge {
            if let Err(e) = filepika_core::operations::child(d.path.parent().unwrap(), &name) {
                d.error = e.to_string();
                cx.notify();
                return;
            }
            0
        } else {
            let Some(n) = name
                .trim()
                .parse::<u64>()
                .ok()
                .and_then(|n| n.checked_mul(1024 * 1024))
                .filter(|&n| n > 0)
            else {
                d.error = "Enter a positive whole number of MiB.".into();
                cx.notify();
                return;
            };
            n
        };
        let d = self.ops.parts.take().unwrap();
        let c = Arc::new(Control::default());
        Self::poll_progress(&c, cx);
        self.ops.running = Some(Active {
            control: c.clone(),
            total: 1,
        });
        self.ops.status = if d.merge { "Merging" } else { "Splitting" }.into();
        self.ops.failed = false;
        let job = cx.background_spawn(async move {
            if d.merge {
                parts::merge(&d.path, &name, &c)
            } else {
                parts::split(&d.path, size, &c)
            }
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |s, cx| {
                s.ops.running = None;
                s.ops.failed = result.is_err();
                s.ops.status = match result {
                    Ok(path) => {
                        for pane in &s.panes {
                            pane.update(cx, |b, cx| b.refresh(cx));
                        }
                        format!("Created {}", path.display())
                    }
                    Err(e) => e.to_string(),
                };
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
impl Dialog {
    pub(super) fn card(&self, t: Palette, cx: &mut Context<Workspace>) -> Div {
        let (title, label, note) = if self.merge {
            (
                "Merge parts",
                "Output filename",
                "Creates a file beside this manifest after SHA-256 verification. Only merge trusted parts.",
            )
        } else {
            (
                "Split file",
                "Part size in MiB",
                "Creates a .parts folder beside the original. Keep the numbered files and FilePika.fpsplit together.",
            )
        };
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
                    .w(px(460.))
                    .bg(rgb(t.canvas))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .p_5()
                    .rounded_xl()
                    .shadow_lg()
                    .child(div().text_lg().font_weight(FontWeight::BOLD).child(title))
                    .child(div().truncate().child(self.path.display().to_string()))
                    .child(div().text_color(rgb(t.muted)).child(note))
                    .child(label)
                    .child(self.value.input(t))
                    .child(div().text_color(rgb(t.error)).child(self.error.clone()))
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap_2()
                            .child(button("parts-cancel", "Cancel", t).on_click(cx.listener(
                                |s, _, _, cx| {
                                    s.ops.parts = None;
                                    cx.notify();
                                },
                            )))
                            .child(
                                button("parts-go", title, t)
                                    .bg(rgb(t.active))
                                    .on_click(cx.listener(|s, _, _, cx| s.run_parts(cx))),
                            ),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::Workspace;
    use gpui::TestAppContext;
    use std::fs;
    #[gpui::test]
    fn split_and_restore_from_manifest(cx2: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("sample.bin");
        let bytes = vec![13; 1024 * 1024 + 33];
        fs::write(&file, &bytes).unwrap();
        let (ws, cx) = cx2.add_window_view(|w, cx| Workspace::new(tmp.path().into(), w, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("down");
        ws.update(cx, |s, cx| s.open_parts(cx));
        cx.simulate_keystrokes("0 enter");
        ws.read_with(cx, |s, _| {
            assert!(!s.ops.parts.as_ref().unwrap().error.is_empty())
        });
        cx.simulate_keystrokes("ctrl-a 1 enter");
        cx.run_until_parked();
        let dir = file.with_added_extension("parts");
        assert_eq!(fs::metadata(dir.join("000002.part")).unwrap().len(), 33);
        let (ws, cx) = cx2.add_window_view(|w, cx| Workspace::new(dir.clone(), w, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("down down down");
        ws.update(cx, |s, cx| s.open_parts(cx));
        ws.read_with(cx, |s, _| assert!(s.ops.parts.as_ref().unwrap().merge));
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        assert_eq!(fs::read(dir.join("sample.bin")).unwrap(), bytes);
    }
}
