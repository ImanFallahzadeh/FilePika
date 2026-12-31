use super::*;
use filepika_core::operations::encryption::{Mode, output_name, process};
use zeroize::{Zeroize, Zeroizing};

pub(super) fn is_age(path: &std::path::Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("age"))
}

pub(super) struct Dialog {
    sources: Vec<PathBuf>,
    mode: Mode,
    output: String,
    inputs: [Prompt; 2],
    focus: usize,
    error: String,
}
impl Drop for Dialog {
    fn drop(&mut self) {
        for field in &mut self.inputs {
            field.text.zeroize();
        }
    }
}

impl Dialog {
    pub(super) fn card(&self, t: Palette, cx: &mut Context<Workspace>) -> Div {
        let decrypt = self.mode == Mode::Decrypt;
        let title = if decrypt { "Decrypt" } else { "Encrypt" };
        let mut card=div().flex().flex_col().gap_2().w(px(500.)).p_5().rounded_xl().shadow_lg().bg(rgb(t.canvas))
            .child(div().text_lg().font_weight(FontWeight::BOLD).child(format!("{title} · {} selected",self.sources.len())))
            .child(div().text_sm().truncate().child(format!("Output   {}",self.output)))
            .child(div().text_xs().text_color(rgb(t.muted)).child(if decrypt{
                "Creates a plaintext copy beside the encrypted file. Open a decrypted TAR to extract it."
            }else{
                "Originals stay in place. Use a unique passphrase of at least 12 characters. Lost passphrases cannot be recovered."
            }));
        for i in 0..if decrypt { 1 } else { 2 } {
            let input = &self.inputs[i];
            let mut masked = field("•".repeat(input.text.chars().count()));
            let offset = |n| input.text[..n].chars().count() * "•".len();
            masked.selection = offset(input.selection.start)..offset(input.selection.end);
            card = card
                .child(div().text_sm().child(if i == 0 {
                    "Passphrase"
                } else {
                    "Confirm passphrase"
                }))
                .child(
                    masked
                        .input(t)
                        .id(("secret", i))
                        .when(i != self.focus, |el| el.opacity(0.55))
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.ops.encryption.as_mut().unwrap().focus = i;
                            cx.notify();
                        })),
                );
        }
        card = card
            .when(!self.error.is_empty(), |el| {
                el.child(
                    div()
                        .text_sm()
                        .text_color(rgb(t.error))
                        .child(self.error.clone()),
                )
            })
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        button("cancel-encryption", "Cancel", t).on_click(cx.listener(
                            |s, _, _, cx| {
                                s.ops.encryption = None;
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        button("apply-encryption", title, t)
                            .bg(rgb(t.active))
                            .on_click(cx.listener(|s, _, _, cx| s.run_encryption(cx))),
                    ),
            );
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

impl Workspace {
    pub(super) fn open_encryption(&mut self, cx: &mut Context<Self>) {
        if self.ops.running.is_some() {
            return;
        }
        let tab = self.panes[self.active].read(cx).current();
        let selected = tab.selected_entries();
        let Some(first) = selected.first() else {
            return;
        };
        let mode = if selected.len() > 1 || first.folder {
            Mode::Bundle
        } else if is_age(&first.path) {
            Mode::Decrypt
        } else {
            Mode::File
        };
        let sources = tab.selected_paths();
        self.prepare_encryption(sources, mode, cx);
    }
    pub(super) fn encrypt_shelf(&mut self, sources: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.prepare_encryption(sources, Mode::Bundle, cx);
    }
    fn prepare_encryption(&mut self, sources: Vec<PathBuf>, mode: Mode, cx: &mut Context<Self>) {
        if sources.iter().any(|p| archive_source(p, cx).is_some()) {
            return;
        }
        let output = match output_name(&sources[0], mode) {
            Ok(name) => name,
            Err(e) => {
                self.ops.status = e.to_string();
                self.ops.failed = true;
                cx.notify();
                return;
            }
        };
        self.ops.encryption = Some(Dialog {
            sources,
            mode,
            output,
            inputs: [field(String::new()), field(String::new())],
            focus: 0,
            error: String::new(),
        });
        cx.notify();
    }

    pub(super) fn encryption_key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let d = self.ops.encryption.as_mut().unwrap();
        match e.keystroke.key.as_str() {
            "escape" => self.ops.encryption = None,
            "tab" if d.mode != Mode::Decrypt => d.focus = 1 - d.focus,
            "enter" if !e.is_held => self.run_encryption(cx),
            _ => {
                d.error.clear();
                d.inputs[d.focus].edit(&e.keystroke, cx);
            }
        }
        cx.notify();
    }

    fn run_encryption(&mut self, cx: &mut Context<Self>) {
        if self.ops.running.is_some() {
            return;
        }
        let Some(d) = &mut self.ops.encryption else {
            return;
        };
        let mode = d.mode;
        let decrypt = mode == Mode::Decrypt;
        let key = &d.inputs[0].text;
        if key.is_empty() || (!decrypt && key.trim().chars().count() < 12) {
            d.error = if decrypt {
                "Enter the passphrase."
            } else {
                "Use at least 12 characters."
            }
            .into();
            cx.notify();
            return;
        }
        if !decrypt && key != &d.inputs[1].text {
            d.error = "Passphrases do not match.".into();
            d.focus = 1;
            cx.notify();
            return;
        }
        let password = Zeroizing::new(std::mem::take(&mut d.inputs[0].text));
        let paths = std::mem::take(&mut d.sources);
        self.ops.encryption = None;
        let control = Arc::new(Control::default());
        self.ops.running = Some(Active {
            control: control.clone(),
            total: 1,
        });
        self.ops.failed = false;
        self.ops.status = if decrypt { "Decrypting" } else { "Encrypting" }.into();
        Self::poll_progress(&control, cx);
        cx.notify();
        let task = cx.background_spawn(async move { process(&paths, mode, password, &control) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |s, cx| {
                let cancelled = s.ops.running.take().unwrap().control.cancelled();
                match result {
                    Ok(output) => {
                        s.ops.redo.clear();
                        s.ops.status = format!("Created {}", output.display());
                        for pane in &s.panes {
                            pane.update(cx, |b, cx| {
                                for i in 0..b.tabs.len() {
                                    b.load_at(i, cx);
                                }
                            });
                        }
                    }
                    Err(_) if cancelled => s.ops.status = "Cancelled".into(),
                    Err(e) => {
                        s.ops.failed = true;
                        s.ops.status = e.to_string();
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::Workspace;
    use gpui::TestAppContext;
    #[gpui::test]
    fn encryption_rejects_mismatch_and_preserves_source(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("note.txt");
        std::fs::write(&source, "example").unwrap();
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(tmp.path().into(), w, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("ctrl-a ctrl-shift-p e n c r y p t enter");
        cx.run_until_parked();
        assert!(cx.debug_bounds("apply-encryption").is_some());
        cx.simulate_keystrokes("a b c d e f g h i j k l tab x enter");
        cx.run_until_parked();
        ws.read_with(cx, |s, _| {
            assert!(s.ops.encryption.as_ref().unwrap().error.contains("match"))
        });
        let target = tmp.path().join("note.txt.age");
        assert!(!target.exists());
        cx.simulate_keystrokes("ctrl-a a b c d e f g h i j k l enter");
        cx.run_until_parked();
        assert!(target.exists());
        assert_eq!(std::fs::read_to_string(source).unwrap(), "example");
    }
}
