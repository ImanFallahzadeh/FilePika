use super::*;
use crate::assistant::{self, Insight};
use crate::llm;

pub(super) struct Panel {
    paths: Vec<PathBuf>,
    input: Prompt,
    query: Result<String, &'static str>,
    job: Option<Arc<Control>>,
    results: Vec<Insight>,
    active: usize,
    status: String,
    answer: String,
    licenses: bool,
}
impl Drop for Panel {
    fn drop(&mut self) {
        if let Some(job) = &self.job {
            job.cancel()
        }
    }
}
impl Workspace {
    pub(super) fn open_assistant(&mut self, cx: &mut Context<Self>) {
        self.ops.menu = None;
        let tab = self.panes[self.active].read(cx).current();
        if archive_source(tab.history.current(), cx).is_some() || self.ops.running.is_some() {
            self.ops.status = "Open a local folder and wait for file operations to finish.".into();
            cx.notify();
            return;
        }
        let paths = tab
            .selected_entries()
            .into_iter()
            .filter(|e| !e.folder && archive_source(&e.path, cx).is_none())
            .take(assistant::LIMIT + 1)
            .map(|e| e.path.clone())
            .collect();
        self.ops.assistant = Some(Panel {
            paths,
            input: field(String::new()),
            query: Err(""),
            job: None,
            results: vec![],
            active: 0,
            status: String::new(),
            answer: String::new(),
            licenses: false,
        });
        cx.notify();
    }
    pub(super) fn assistant_key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let k = &e.keystroke;
        let Some(p) = &mut self.ops.assistant else {
            return;
        };
        match k.key.as_str() {
            "escape" if p.licenses => p.licenses = false,
            "escape" => self.ops.assistant = None,
            _ if p.licenses => return,
            _ if p.job.is_some() => return,
            "enter" if !e.is_held => {
                if k.modifiers.shift && llm::AVAILABLE {
                    self.generate_answer(false, cx)
                } else if k.modifiers.control || k.modifiers.platform {
                    self.analyze_selection(cx)
                } else {
                    self.assistant_search(cx)
                }
            }
            "left" | "right" if k.modifiers.alt && !p.results.is_empty() => {
                p.active = if k.key == "left" {
                    p.active.saturating_sub(1)
                } else {
                    (p.active + 1).min(p.results.len() - 1)
                };
            }
            _ => {
                let before = p.input.text.clone();
                p.input.edit(k, cx);
                if p.input.text.len() > 1024 {
                    p.input = field(before);
                    p.status = "Use up to 1,024 bytes.".into();
                } else if p.input.text != before {
                    p.status.clear();
                    p.answer.clear();
                    p.results.clear();
                    p.active = 0;
                }
                p.query = assistant::translate(&p.input.text, jiff::Zoned::now().date());
            }
        }
        cx.notify();
    }
    fn assistant_search(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.ops.assistant.as_mut().filter(|p| p.job.is_none()) else {
            return;
        };
        match assistant::translate(&p.input.text, jiff::Zoned::now().date()) {
            Ok(query) => {
                self.ops.assistant = None;
                self.open_smart(query, cx)
            }
            Err(msg) => {
                p.status = msg.into();
                cx.notify()
            }
        }
    }
    fn analyze_selection(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.ops.assistant.as_mut().filter(|p| p.job.is_none()) else {
            return;
        };
        if p.paths.is_empty() || p.paths.len() > assistant::LIMIT {
            p.status = format!(
                "Select 1–{} files, then reopen the assistant.",
                assistant::LIMIT
            );
            cx.notify();
            return;
        }
        let control = Arc::new(Control::default());
        p.job = Some(control.clone());
        p.results.clear();
        p.active = 0;
        p.answer.clear();
        p.status = "Reading selection locally… Esc to cancel".into();
        let paths = p.paths.clone();
        let question = p.input.text.clone();
        let worker = control.clone();
        let task =
            cx.background_spawn(async move { assistant::analyze(paths, &question, &worker) });
        cx.spawn(async move |this, cx| {
            let results = task.await;
            let _ = this.update(cx, |s, cx| {
                let Some(p) = s
                    .ops
                    .assistant
                    .as_mut()
                    .filter(|p| p.job.as_ref().is_some_and(|j| Arc::ptr_eq(j, &control)))
                else {
                    return;
                };
                p.job = None;
                p.status = if results.len() != p.paths.len() {
                    format!(
                        "Skipped {} links or unavailable items.",
                        p.paths.len() - results.len()
                    )
                } else {
                    String::new()
                };
                p.results = results;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn generate_answer(&mut self, files: bool, cx: &mut Context<Self>) {
        let Some(p) = self.ops.assistant.as_mut().filter(|p| p.job.is_none()) else {
            return;
        };
        p.answer.clear();
        p.results.clear();
        p.active = 0;
        if files && !(1..=assistant::LIMIT).contains(&p.paths.len()) {
            p.status = format!(
                "Select 1–{} files and reopen the assistant.",
                assistant::LIMIT
            );
            cx.notify();
            return;
        }
        if !files && p.input.text.trim().is_empty() {
            p.status = "Type a question or select files to summarize.".into();
            cx.notify();
            return;
        }
        p.status = if files {
            "Reading selected files locally…"
        } else {
            "Loading SmolLM2… Esc to cancel"
        }
        .into();
        let question = p.input.text.clone();
        let paths = if files { p.paths.clone() } else { Vec::new() };
        let control = Arc::new(Control::default());
        p.job = Some(control.clone());
        let worker = control.clone();
        let (tx, rx) = async_channel::bounded(2);
        let task=cx.background_spawn(async move{
            let mut results=assistant::analyze(paths,&question,&worker);
            results.retain(|item|item.has_passage);
            if files && results.is_empty(){
                return (results,Err("No matching excerpts. Try keywords from the file or leave the question blank for a summary.".to_owned()))
            }
            let passages=results.iter().map(|r|r.summary.clone()).collect::<Vec<_>>();
            let output=llm::generate(&question,&passages,&worker,|text|{let _=tx.try_send(text);});
            (results,output)
        });
        cx.spawn(async move |this, cx| {
            while let Ok(answer) = rx.recv().await {
                if this
                    .update(cx, |s, cx| {
                        if let Some(p) =
                            s.ops.assistant.as_mut().filter(|p| {
                                p.job.as_ref().is_some_and(|j| Arc::ptr_eq(j, &control))
                            })
                        {
                            p.answer = answer;
                            p.status = "Generating on CPU… Esc to cancel".into();
                            cx.notify()
                        }
                    })
                    .is_err()
                {
                    return;
                }
            }
            let (results, output) = task.await;
            let _ = this.update(cx, |s, cx| {
                let Some(p) = s
                    .ops
                    .assistant
                    .as_mut()
                    .filter(|p| p.job.as_ref().is_some_and(|j| Arc::ptr_eq(j, &control)))
                else {
                    return;
                };
                p.job = None;
                p.results = results;
                match output {
                    Ok(answer) => {
                        p.answer = answer;
                        p.status = if files {
                            format!(
                                "Used excerpts from {} of {} files. Check the sources below.",
                                p.results.len(),
                                p.paths.len()
                            )
                        } else {
                            "Generated from your prompt only.".into()
                        };
                    }
                    Err(e) => {
                        p.answer.clear();
                        p.status = e
                    }
                }
                cx.notify()
            });
        })
        .detach();
        cx.notify();
    }
    fn assistant_review(&mut self, rename: bool, cx: &mut Context<Self>) {
        let Some(panel) = self.ops.assistant.as_ref() else {
            return;
        };
        let Some(item) = panel.results.get(panel.active) else {
            return;
        };
        if rename {
            let Some(name) = item.suggestion.clone() else {
                return;
            };
            let end = std::path::Path::new(&name).file_stem().unwrap().len();
            self.ops.prompt = Some(Prompt {
                command: Command::Rename,
                path: item.path.clone(),
                text: name,
                selection: 0..end,
                trash_paths: vec![],
            });
            self.ops.assistant = None;
        } else {
            let category = item.category;
            let paths = panel
                .results
                .iter()
                .filter(|i| i.category == category)
                .map(|i| i.path.clone())
                .collect();
            self.ops.assistant = None;
            self.suggest_tag(paths, category, cx);
        }
        cx.notify();
    }
}
impl Panel {
    pub(super) fn card(&self, t: Palette, cx: &mut Context<Workspace>) -> Div {
        let note = |s: String| div().text_xs().text_color(rgb(t.muted)).child(s);
        let busy = self.job.is_some();
        if self.licenses {
            return div()
                .absolute()
                .inset_0()
                .occlude()
                .bg(rgba(0x00000088))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .w(px(580.))
                        .bg(rgb(t.canvas))
                        .rounded_xl()
                        .p_4()
                        .text_color(rgb(t.text))
                        .child(
                            button("llm-back", "Back to assistant", t).on_click(cx.listener(
                                |s, _, _, cx| {
                                    if let Some(p) = &mut s.ops.assistant {
                                        p.licenses = false;
                                        cx.notify()
                                    }
                                },
                            )),
                        )
                        .child(
                            div()
                                .id("llm-notice")
                                .max_h(px(330.))
                                .overflow_y_scroll()
                                .text_xs()
                                .child(llm::NOTICE),
                        ),
                );
        }
        let mut card = div()
            .w(px(610.))
            .p_5()
            .rounded_xl()
            .shadow_lg()
            .bg(rgb(t.canvas))
            .text_color(rgb(t.text))
            .text_sm()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_xl()
                            .font_weight(FontWeight::BOLD)
                            .child("Local AI Assistant"),
                    )
                    .child(div().text_xs().text_color(rgb(t.accent)).child("ON DEVICE"))
                    .child(
                        button("assistant-close", if busy { "Cancel" } else { "Close" }, t)
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.ops.assistant = None;
                                cx.notify()
                            })),
                    ),
            )
            .child("Describe files to find, or ask about your selection")
            .child(self.input.input(t))
            .child(if self.input.text.is_empty() {
                note("Try “PDFs over 2 MB last week” or leave blank for a summary.".into())
            } else {
                note(match &self.query {
                    Ok(q) => format!("Search filters · {q}"),
                    Err(e) => e.to_string(),
                })
                .truncate()
            });
        if !busy {
            card = card.child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        button("assistant-find", "Instant Search", t)
                            .bg(rgb(t.active))
                            .on_click(cx.listener(|s, _, _, cx| s.assistant_search(cx))),
                    )
                    .child(
                        button(
                            "assistant-analyze",
                            if self.input.text.trim().is_empty() {
                                "Summarize selection"
                            } else {
                                "Find passages"
                            },
                            t,
                        )
                        .bg(rgb(t.surface))
                        .on_click(cx.listener(|s, _, _, cx| s.analyze_selection(cx))),
                    )
                    .child(div().flex().items_center().child(note(
                        if self.paths.len() > assistant::LIMIT {
                            "Too many files".into()
                        } else {
                            format!("{} selected", self.paths.len())
                        },
                    ))),
            );
        }
        if !busy && llm::AVAILABLE {
            card=card.child(div().flex().items_center().gap_2()
                .child(button("assistant-generate","Generate",t).bg(rgb(t.active)).on_click(cx.listener(|s,_,_,cx|s.generate_answer(false,cx))))
                .child(button("assistant-ask-files",if self.input.text.trim().is_empty(){"AI summary"}else{"Ask files"},t).bg(rgb(t.surface)).on_click(cx.listener(|s,_,_,cx|s.generate_answer(true,cx))))
                .child(button("assistant-notice","SmolLM2 · Licenses",t).on_click(cx.listener(|s,_,_,cx|{if let Some(p)=&mut s.ops.assistant{p.licenses=true;cx.notify()}}))))
                .child(note("Shift + Enter generates from the prompt alone. Ask files uses selected excerpts.".into()));
        }
        if !self.status.is_empty() {
            card = card.child(note(self.status.clone()));
        }
        if !self.answer.is_empty() {
            let answer = self.answer.clone();
            card = card.child(
                div()
                    .rounded_lg()
                    .bg(rgb(t.surface))
                    .p_3()
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .text_color(rgb(t.accent))
                                    .child("SmolLM2 · Check for mistakes"),
                            )
                            .when(!busy, |row| {
                                row.child(button("answer-copy", "Copy answer", t).on_click(
                                    cx.listener(move |_, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            answer.clone(),
                                        ))
                                    }),
                                ))
                            }),
                    )
                    .child(
                        div()
                            .id("generated-text")
                            .max_h(px(185.))
                            .overflow_y_scroll()
                            .child(self.answer.clone()),
                    ),
            );
        }
        if let Some(item) = self.results.get(self.active) {
            let count = self
                .results
                .iter()
                .filter(|i| i.category == item.category)
                .count();
            let text = item.summary.clone();
            let mut result = div()
                .flex()
                .flex_col()
                .gap_2()
                .rounded_lg()
                .p_3()
                .bg(rgb(t.surface))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_weight(FontWeight::BOLD)
                                .child(
                                    item.path
                                        .file_name()
                                        .unwrap_or_default()
                                        .to_string_lossy()
                                        .into_owned(),
                                ),
                        )
                        .child(note(format!(
                            "{} / {}",
                            self.active + 1,
                            self.results.len()
                        )))
                        .when(self.results.len() > 1, |row| {
                            row.child(button("assistant-prev", "Prev", t).on_click(cx.listener(
                                |s, _, _, cx| {
                                    if let Some(p) = &mut s.ops.assistant {
                                        p.active = p.active.saturating_sub(1);
                                        cx.notify()
                                    }
                                },
                            )))
                            .child(
                                button("assistant-next", "Next", t).on_click(cx.listener(
                                    |s, _, _, cx| {
                                        if let Some(p) = &mut s.ops.assistant {
                                            p.active = (p.active + 1).min(p.results.len() - 1);
                                            cx.notify()
                                        }
                                    },
                                )),
                            )
                        }),
                )
                .child(
                    div()
                        .text_color(rgb(t.accent))
                        .child(format!("{} · {count} in this category", item.category)),
                )
                .child(
                    div()
                        .id(("assistant-text", self.active))
                        .max_h(px(170.))
                        .overflow_y_scroll()
                        .child(text.clone()),
                );
            if let Some(name) = &item.suggestion {
                result = result.child(note(format!("Suggested name · {name}")).truncate())
            }
            card = card.child(result).child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        button("assistant-copy", "Copy text", t).on_click(cx.listener(
                            move |_, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()))
                            },
                        )),
                    )
                    .when(item.suggestion.is_some(), |row| {
                        row.child(
                            button("assistant-rename", "Review rename", t)
                                .on_click(cx.listener(|s, _, _, cx| s.assistant_review(true, cx))),
                        )
                    })
                    .child(
                        button("assistant-tag", "Review group tag", t)
                            .on_click(cx.listener(|s, _, _, cx| s.assistant_review(false, cx))),
                    ),
            );
        } else if !busy {
            card=card.child(note("Enter searches the name index. Ctrl/Cmd + Enter reads up to 12 selected files, including OCR when available. No files are changed automatically.".into()));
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
                    .id("assistant-scroll")
                    .max_h(relative(0.95))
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
    fn assistant_reviews_changes_before_rename(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("scan.txt");
        std::fs::write(&path, "Payment for invoice. Payment is due Monday.").unwrap();
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(tmp.path().into(), w, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("down ctrl-shift-i ctrl-enter");
        cx.run_until_parked();
        ws.read_with(cx, |s, _| {
            let p = s.ops.assistant.as_ref().unwrap();
            assert_eq!(p.results.len(), 1);
            assert_eq!(p.results[0].category, "Finance");
        });
        let point = cx.debug_bounds("assistant-rename").unwrap().center();
        cx.simulate_click(point, Modifiers::none());
        cx.run_until_parked();
        ws.read_with(cx, |s, _| {
            assert!(s.ops.assistant.is_none());
            assert_eq!(s.ops.prompt.as_ref().unwrap().path, path);
        });
        cx.simulate_keystrokes("escape ctrl-shift-i p d f enter");
        cx.run_until_parked();
        ws.read_with(cx, |s, _| assert!(s.ops.instant.visible));
        assert!(path.exists());
    }
}
