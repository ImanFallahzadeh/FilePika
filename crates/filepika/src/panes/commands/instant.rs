use super::*;
use filepika_core::search::instant::{
    self, Results,
    live::{Live, Monitor},
};
#[cfg(not(test))]
use std::time::Duration;

#[derive(Default)]
pub(super) struct Search {
    pub(super) visible: bool,
    input: Option<Prompt>,
    results: Option<Results>,
    selected: usize,
    query: Option<Arc<Control>>,
    indexing: Option<Arc<Control>>,
    live: Option<(Live, Task<()>)>,
    resumed: bool,
    dirty: bool,
    roots: Vec<PathBuf>,
    clearing: bool,
    status: String,
    error: Option<String>,
    #[cfg(test)]
    cache: Option<PathBuf>,
}

impl Drop for Search {
    fn drop(&mut self) {
        for task in [&self.query, &self.indexing].into_iter().flatten() {
            task.cancel();
        }
    }
}

impl Search {
    fn file(&self) -> Result<PathBuf, String> {
        #[cfg(test)]
        return self
            .cache
            .clone()
            .ok_or_else(|| "Missing test cache".into());
        #[cfg(not(test))]
        dirs::cache_dir()
            .map(|p| p.join("FilePika/InstantSearch/files-v1.sqlite"))
            .ok_or_else(|| "No local cache directory".into())
    }
    fn close(&mut self) {
        self.visible = false;
        self.input = None;
        self.results = None;
        if let Some(old) = self.query.take() {
            old.cancel();
        }
    }

    fn shift(&mut self, delta: isize) {
        let count = self.results.as_ref().map_or(0, |r| r.hits.len());
        self.selected = self
            .selected
            .saturating_add_signed(delta)
            .min(count.saturating_sub(1));
    }
}

enum Scope {
    Local,
    Folder(PathBuf),
    Refresh(Vec<PathBuf>),
    Clear,
}

impl Workspace {
    pub(in crate::panes) fn open_instant(&mut self, cx: &mut Context<Self>) {
        self.open_smart(String::new(), cx);
    }

    pub(in crate::panes) fn open_smart(&mut self, query: String, cx: &mut Context<Self>) {
        self.ops.menu = None;
        let search = &mut self.ops.instant;
        search.visible = true;
        search.input = Some(field(query));
        self.run_instant(cx);
    }

    fn run_instant(&mut self, cx: &mut Context<Self>) {
        self.ops.instant.results = None;
        self.ops.instant.selected = 0;
        self.query_index(cx);
    }

    fn query_index(&mut self, cx: &mut Context<Self>) {
        let search = &mut self.ops.instant;
        search.dirty = false;
        if let Some(old) = search.query.take() {
            old.cancel();
        }
        search.error = None;
        let Some(input) = &search.input else { return };
        let text = input.text.clone();
        let tags = text
            .split_whitespace()
            .filter_map(|word| {
                let word = word.to_lowercase();
                let name = word.strip_prefix("tag:")?;
                let tag = cx
                    .global::<Library>()
                    .tags
                    .iter()
                    .find(|t| t.name.to_lowercase() == name)?;
                // Instant Search only indexes paths representable as SQLite text.
                let paths = tag
                    .paths
                    .iter()
                    .filter(|p| p.to_str().is_some())
                    .cloned()
                    .collect();
                Some((name.to_owned(), paths))
            })
            .collect();
        let file = search.file();
        let control = Arc::new(Control::default());
        search.query = Some(control.clone());
        cx.notify();
        cx.spawn(async move |this, cx| {
            #[cfg(not(test))]
            if !text.is_empty() {
                cx.background_executor()
                    .timer(Duration::from_millis(75))
                    .await;
            }
            if control.cancelled() {
                return;
            }
            let token = control.clone();
            let found = cx
                .background_executor()
                .spawn(async move { instant::find_tagged(&file?, &text, token, &tags) })
                .await;
            let _ = this.update(cx, |s, cx| {
                if control.cancelled() {
                    return;
                }
                let state = &mut s.ops.instant;
                state.query = None;
                match found {
                    Ok(results) => {
                        if let Some(old) = state
                            .results
                            .as_ref()
                            .and_then(|r| r.hits.get(state.selected))
                        {
                            state.selected = results
                                .hits
                                .iter()
                                .position(|h| h.path == old.path)
                                .unwrap_or_default();
                        }
                        state.roots.clone_from(&results.roots);
                        state.results = Some(results);
                        if !state.resumed && state.indexing.is_none() && !state.roots.is_empty() {
                            // Reconcile changes made while FilePika was closed.
                            let roots = state.roots.clone();
                            s.build_instant(Scope::Refresh(roots), cx);
                        } else if state.dirty {
                            s.query_index(cx);
                        }
                    }
                    Err(e) => state.error = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn watch_index(&mut self, monitor: Result<Monitor, String>, cx: &mut Context<Self>) {
        let (sender, receiver) = async_channel::unbounded();
        let live = monitor.and_then(|m| {
            m.start(move |message| {
                let _ = sender.try_send(message);
            })
        });
        let live = match live {
            Ok(live) => live,
            Err(error) => {
                self.ops.instant.status = format!("Manual refresh · {error}");
                return;
            }
        };
        let task = cx.spawn(async move |this, cx| {
            while let Ok(message) = receiver.recv().await {
                if this
                    .update(cx, |s, cx| s.index_changed(message, cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        self.ops.instant.live = Some((live, task));
    }

    fn index_changed(&mut self, message: Result<&str, String>, cx: &mut Context<Self>) {
        let state = &mut self.ops.instant;
        if state.indexing.is_some() {
            return;
        }
        match message {
            Ok(backend) => {
                state.status = format!("Live · {backend}");
                if state.visible {
                    if state.query.is_some() {
                        state.dirty = true;
                    } else {
                        self.query_index(cx);
                    }
                }
            }
            Err(error) => state.status = format!("Paused · {error}"),
        }
        cx.notify();
    }

    fn build_instant(&mut self, scope: Scope, cx: &mut Context<Self>) {
        let state = &mut self.ops.instant;
        if state.indexing.is_some() {
            return;
        }
        state.resumed = true;
        let file = state.file();
        let control = Arc::new(Control::default());
        state.indexing = Some(control.clone());
        state.clearing = matches!(scope, Scope::Clear);
        state.status = if state.clearing {
            "Clearing index…"
        } else {
            "Indexing…"
        }
        .into();
        state.error = None;
        cx.notify();
        let (tx, rx) = async_channel::bounded(1);
        let job = cx.background_spawn(async move {
            let file = file?;
            let roots = match scope {
                Scope::Local => drives::search_roots(),
                Scope::Folder(path) => vec![path],
                Scope::Refresh(roots) => roots,
                Scope::Clear => return instant::clear(&file).map(|_| None),
            };
            // GPUI's deterministic scheduler cannot be woken by an OS thread.
            // Core tests exercise native watchers. UI tests inject their messages.
            let monitor = if cfg!(test) {
                Err("Test scheduler".to_string())
            } else {
                Monitor::subscribe(&file, &roots)
            };
            if control.cancelled() {
                return Err("Indexing cancelled".to_string());
            }
            instant::rebuild(&file, &roots, &control, |count| {
                let _ = tx.try_send(count);
            })?;
            Ok(Some((roots, monitor)))
        });
        cx.spawn(async move |this, cx| {
            while let Ok(count) = rx.recv().await {
                if this
                    .update(cx, |s, cx| {
                        s.ops.instant.status = format!("Indexing · {count} items");
                        if s.ops.instant.visible {
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    return;
                }
            }
            let outcome = job.await;
            let _ = this.update(cx, |s, cx| {
                let state = &mut s.ops.instant;
                state.indexing = None;
                state.clearing = false;
                match outcome {
                    Ok(Some((roots, monitor))) => {
                        state.live = None;
                        state.roots = roots;
                        s.watch_index(monitor, cx);
                    }
                    Ok(None) => {
                        state.live = None;
                        state.roots.clear();
                        state.status = "Index cleared".into();
                    }
                    Err(e) => state.status = e,
                }
                if s.ops.instant.visible {
                    s.run_instant(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn use_hit(&mut self, index: usize, parent: bool, cx: &mut Context<Self>) {
        let search = &mut self.ops.instant;
        let Some(hit) = search.results.as_ref().and_then(|r| r.hits.get(index)) else {
            return;
        };
        let path = hit.path.clone();
        let folder = hit.folder;
        if !path.exists() {
            search.error = Some("Item unavailable. Refresh the index.".into());
            cx.notify();
            return;
        }
        search.close();
        self.panes[self.active].update(cx, |b, cx| {
            if parent && let Some(dir) = path.parent() {
                b.visit(dir.to_owned(), cx);
            } else if folder {
                b.visit(path, cx);
            } else {
                b.launch_file(path, cx);
            }
        });
        cx.notify();
    }

    pub(super) fn instant_key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let state = &mut self.ops.instant;
        let k = &e.keystroke;
        match k.key.as_str() {
            "escape" => state.close(),
            "f5" if !e.is_held && !state.roots.is_empty() => {
                let roots = state.roots.clone();
                self.build_instant(Scope::Refresh(roots), cx);
            }
            "up" => state.shift(-1),
            "down" => state.shift(1),
            "pageup" => state.shift(-6),
            "pagedown" => state.shift(6),
            "enter" => {
                let index = state.selected;
                self.use_hit(index, k.modifiers.control || k.modifiers.platform, cx);
                return;
            }
            _ => {
                let Some(input) = &mut state.input else {
                    return;
                };
                let before = input.text.clone();
                input.edit(k, cx);
                if input.text != before {
                    self.run_instant(cx);
                }
            }
        }
        cx.notify();
    }

    pub(super) fn instant_card(&self, t: Palette, cx: &mut Context<Self>) -> Div {
        let s = &self.ops.instant;
        let current = self.panes[self.active]
            .read(cx)
            .current()
            .history
            .current()
            .to_owned();
        let mut actions = div().flex().items_center().gap_1().text_xs();
        if s.clearing {
            actions = actions.child("Removing cached names and paths…");
        } else if let Some(control) = &s.indexing {
            let token = control.clone();
            actions = actions.child(
                button("stop-index", "Cancel", t)
                    .on_click(cx.listener(move |_, _, _, _| token.cancel())),
            );
        } else {
            actions = actions.child(
                button("index-drives", "Index local drives", t)
                    .bg(rgb(t.active))
                    .on_click(cx.listener(|s, _, _, cx| s.build_instant(Scope::Local, cx))),
            );
            if archive_source(&current, cx).is_none() {
                actions = actions.child(button("index-folder", "Index this folder", t).on_click(
                    cx.listener(move |s, _, _, cx| {
                        s.build_instant(Scope::Folder(current.clone()), cx)
                    }),
                ));
            }
            if !s.roots.is_empty() {
                let roots = s.roots.clone();
                actions = actions.child(button("refresh-index", "Refresh · F5", t).on_click(
                    cx.listener(move |s, _, _, cx| {
                        s.build_instant(Scope::Refresh(roots.clone()), cx)
                    }),
                ));
            }
            actions = actions.child(
                button("clear-index", "Clear index", t)
                    .on_click(cx.listener(|s, _, _, cx| s.build_instant(Scope::Clear, cx))),
            );
        }
        let input = s.input.as_ref().unwrap();
        if !input.text.trim().is_empty()
            && s.error.is_none()
            && s.query.is_none()
            && !s.roots.is_empty()
        {
            let query = input.text.clone();
            actions = actions.child(
                button("save-smart", "Save smart folder", t)
                    .on_click(cx.listener(move |s, _, _, cx| s.save_smart(query.clone(), cx))),
            );
        }
        let mut list = div()
            .flex()
            .flex_col()
            .min_h_0()
            .overflow_hidden()
            .on_scroll(cx.listener(|s, e: &ScrollEvent, _, cx| {
                let delta = e.delta.pixel_delta(px(1.)).y;
                s.ops.instant.shift(if delta > px(0.) { -1 } else { 1 });
                cx.stop_propagation();
                cx.notify();
            }));
        let mut caption = String::new();
        if let Some(r) = &s.results {
            let n = r.hits.len();
            if r.roots.is_empty() {
                caption = if s.indexing.is_some() {
                    "Results will appear when indexing finishes."
                } else {
                    "Choose a scope above to build your first local index."
                }
                .into();
            } else {
                caption = format!(
                    "{} indexed · {} skipped · {}",
                    r.indexed,
                    r.skipped,
                    r.roots
                        .iter()
                        .map(|p| p.display().to_string())
                        .collect::<Vec<_>>()
                        .join(", ")
                );
                if !input.text.trim().is_empty() {
                    let suffix = if n == instant::LIMIT { "+" } else { "" };
                    caption = format!("{n}{suffix} matches · {caption}");
                }
            }
            let start = s.selected.saturating_sub(2).min(n.saturating_sub(6));
            for (i, hit) in r.hits.iter().enumerate().skip(start).take(6) {
                let selected = s.selected == i;
                let name = hit
                    .path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                let path = hit.path.parent().unwrap_or(&hit.path).display().to_string();
                list =
                    list.child(
                        div()
                            .id(("instant-result", i))
                            .debug_selector(move || format!("instant-result-{i}"))
                            .flex()
                            .items_center()
                            .gap_2()
                            .rounded_md()
                            .px_3()
                            .h(px(46.))
                            .cursor_pointer()
                            .when(selected, |el| el.bg(rgb(t.active)))
                            .hover(move |el| el.bg(rgb(t.hover)))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(div().truncate().child(name))
                                    .child(
                                        div()
                                            .truncate()
                                            .text_xs()
                                            .text_color(rgb(t.muted))
                                            .child(path),
                                    ),
                            )
                            .child(div().text_xs().text_color(rgb(t.muted)).child(
                                hit.size.map(view::bytes).unwrap_or_else(|| "Folder".into()),
                            ))
                            .on_click(cx.listener(move |s, e: &ClickEvent, _, cx| {
                                s.use_hit(i, e.modifiers().control || e.modifiers().platform, cx)
                            })),
                    );
            }
        }
        if s.query.is_some() && s.results.is_none() {
            caption = "Searching…".into();
        }
        let card = div()
            .w(px(640.))
            .max_h(relative(0.96))
            .p_4()
            .flex()
            .flex_col()
            .gap_2()
            .rounded_xl()
            .shadow_lg()
            .bg(rgb(t.canvas))
            .border_1()
            .border_color(rgb(t.line))
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .text_lg()
                            .font_weight(FontWeight::BOLD)
                            .child("Instant Search"),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .text_color(rgb(t.muted))
                            .child(s.status.clone()),
                    )
                    .child(button("close-instant", "Close", t).on_click(cx.listener(
                        |s, _, _, cx| {
                            s.ops.instant.close();
                            cx.notify();
                        },
                    ))),
            )
            .child(input.input(t))
            .child(div().text_xs().text_color(rgb(t.muted)).child(
                "Name   tag:work   ext:pdf   path:work   size:>1mb   after:2026-01-01   before:2027-01-01",
            ))
            .child(actions)
            .child(
                div()
                    .truncate()
                    .text_xs()
                    .text_color(rgb(if s.error.is_some() { t.error } else { t.muted }))
                    .child(s.error.clone().unwrap_or(caption)),
            )
            .child(list)
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(t.muted))
                    .child("↑ ↓ Select    Enter Open    Ctrl+Enter Open parent    Esc Close"),
            );
        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(0x00000088))
            .child(card)
    }
}

#[cfg(test)]
mod tests {
    use super::Workspace;
    use gpui::{Modifiers, TestAppContext};

    #[gpui::test]
    fn tag_and_reopen_live_smart_folder(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("files");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("photo.jpg"), "image").unwrap();
        std::fs::write(root.join("report.txt"), "text").unwrap();
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(root.clone(), w, cx));
        ws.update(cx, |s, _| {
            s.ops.instant.cache = Some(tmp.path().join("cache/index.db"))
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("ctrl-a ctrl-shift-g w o r k");
        cx.run_until_parked();
        let color = cx.debug_bounds("tag-color-2").unwrap().center();
        cx.simulate_click(color, Modifiers::none());
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        ws.read_with(cx, |_, cx| {
            let tags = &cx.global::<super::Library>().tags;
            assert_eq!(tags[0].paths.len(), 2);
            assert_eq!(tags[0].color, 0xf2bd40);
        });
        for id in ["tag-0", "index-folder", "save-smart"] {
            let point = cx
                .debug_bounds(id)
                .unwrap_or_else(|| panic!("Missing {id}"))
                .center();
            cx.simulate_click(point, Modifiers::none());
            cx.run_until_parked();
        }
        cx.simulate_keystrokes("m i n e enter escape");
        cx.run_until_parked();
        let open = cx.debug_bounds("smart-0").unwrap().center();
        cx.simulate_click(open, Modifiers::none());
        cx.run_until_parked();
        assert!(cx.debug_bounds("instant-result-1").is_some());
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        let remove = cx.debug_bounds("remove-smart-0").unwrap().center();
        cx.simulate_click(remove, Modifiers::none());
        cx.run_until_parked();
        assert!(cx.debug_bounds("smart-0").is_none());
        assert!(root.join("photo.jpg").exists());
    }

    #[gpui::test]
    fn instant_search_keyboard_and_cached_navigation(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("files");
        let sub = root.join("Work");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(sub.join("Invoice.txt"), "bill").unwrap();
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(root.clone(), w, cx));
        ws.update(cx, |s, _| {
            s.ops.instant.cache = Some(tmp.path().join("cache/index.db"))
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("ctrl-shift-f");
        cx.run_until_parked();
        let build = cx.debug_bounds("index-folder").unwrap().center();
        cx.simulate_click(build, Modifiers::none());
        cx.run_until_parked();
        cx.simulate_keystrokes("i n v o");
        cx.run_until_parked();
        assert!(cx.debug_bounds("instant-result-0").is_some());
        cx.simulate_keystrokes("ctrl-enter");
        cx.run_until_parked();
        ws.read_with(cx, |s, cx| {
            assert!(!s.ops.instant.visible);
            let tab = s.panes[0].read(cx).current();
            assert_eq!(tab.history.current(), sub);
            assert!(!tab.recursive);
        });
        let open = cx.debug_bounds("instant-search").unwrap().center();
        cx.simulate_click(open, Modifiers::none());
        cx.simulate_keystrokes("w o r k");
        cx.run_until_parked();
        assert!(cx.debug_bounds("instant-result-0").is_some());
        std::fs::create_dir(root.join("Workshop")).unwrap();
        cx.simulate_keystrokes("f5");
        cx.run_until_parked();
        assert!(cx.debug_bounds("instant-result-1").is_some());
        let db = tmp.path().join("cache/index.db");
        std::fs::remove_dir(root.join("Workshop")).unwrap();
        super::instant::rebuild(&db, &[root], &super::Control::default(), |_| {}).unwrap();
        ws.update(cx, |s, cx| s.index_changed(Ok("test"), cx));
        cx.run_until_parked();
        assert!(cx.debug_bounds("instant-result-0").is_some());
        assert!(cx.debug_bounds("instant-result-1").is_none());
        let clear = cx.debug_bounds("clear-index").unwrap().center();
        cx.simulate_click(clear, Modifiers::none());
        cx.run_until_parked();
        assert!(cx.debug_bounds("instant-result-0").is_none());
        cx.simulate_keystrokes("escape ctrl-f");
        assert!(ws.read_with(cx, |s, cx| s.panes[0].read(cx).current().recursive));
    }
}
