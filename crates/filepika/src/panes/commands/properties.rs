mod integrity;
use super::*;
use filepika_core::search::{is_link, local_time, walk};

pub(super) struct Properties {
    path: PathBuf,
    rows: Vec<(&'static str, String)>,
    token: Arc<()>,
    integrity: Option<integrity::Integrity>,
}

impl Workspace {
    pub(super) fn show_properties(&mut self, cx: &mut Context<Self>) {
        let tab = self.panes[self.active].read(cx).current();
        if tab.marked.len() > 1 {
            self.ops.status = "Select one item for Properties".into();
            cx.notify();
            return;
        }
        let path = tab
            .selected
            .map(|i| tab.listing.entries[tab.visible[i]].path.clone())
            .unwrap_or_else(|| tab.history.current().to_owned());
        let token = Arc::new(());
        let weak = Arc::downgrade(&token);
        let request = weak.clone();
        self.ops.properties = Some(Properties {
            path: path.clone(),
            rows: vec![("Status", "Reading details…".into())],
            token,
            integrity: None,
        });
        cx.notify();
        let job = cx.background_spawn(async move {
            let meta = match std::fs::symlink_metadata(&path) {
                Ok(m) => m,
                Err(e) => return (vec![("Error", e.to_string())], false),
            };
            let link = is_link(&meta);
            let kind = if link {
                "Link".into()
            } else if meta.is_dir() {
                "Folder".into()
            } else if meta.is_file() {
                path.extension()
                    .map(|s| format!("{} file", s.to_string_lossy().to_uppercase()))
                    .unwrap_or_else(|| "File".into())
            } else {
                "Special file".into()
            };
            let mut rows = vec![("Type", kind)];
            if !link && meta.is_dir() {
                let totals = walk(&path, true, || weak.strong_count() == 0, |_| true);
                rows.push(("Size", size_label(totals.bytes)));
                rows.push((
                    "Contains",
                    format!(
                        "{} files · {} folders · {} skipped",
                        totals.files, totals.folders, totals.skipped
                    ),
                ));
            } else if meta.is_file() && !link {
                rows.push(("Size", size_label(meta.len())))
            }
            for (label, value) in [
                ("Created", meta.created()),
                ("Modified", meta.modified()),
                ("Accessed", meta.accessed()),
            ] {
                if let Some(date) = value.ok().and_then(local_time) {
                    rows.push((label, date))
                }
            }
            rows.push((
                "Read-only",
                if meta.permissions().readonly() {
                    "Yes".into()
                } else {
                    "No".into()
                },
            ));
            (rows, meta.is_file() && !link)
        });

        cx.spawn(async move |this, cx| {
            let (rows, file) = job.await;
            let _ = this.update(cx, |s, cx| {
                if let Some(p) = &mut s.ops.properties
                    && request.ptr_eq(&Arc::downgrade(&p.token))
                {
                    p.rows = rows;
                    p.integrity = file.then(Default::default);
                    cx.notify();
                }
            });
        })
        .detach();
    }
    pub(super) fn properties_card(&self, t: Palette, cx: &mut Context<Self>) -> Option<Div> {
        let props = self.ops.properties.as_ref()?;
        let path = props.path.display().to_string();
        let card = div()
            .id("properties")
            .debug_selector(|| "properties".into())
            .flex()
            .flex_col()
            .gap_3()
            .max_h(relative(0.90))
            .overflow_y_scroll()
            .w(px(540.))
            .p_5()
            .bg(rgb(t.canvas))
            .border_1()
            .border_color(rgb(t.line))
            .rounded_xl()
            .shadow_lg()
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::BOLD)
                    .child("Properties"),
            )
            .child(div().text_xs().text_color(rgb(t.muted)).child(path.clone()))
            .children(props.rows.iter().map(|(label, value)| {
                div()
                    .flex()
                    .gap_3()
                    .child(div().w(px(90.)).text_color(rgb(t.muted)).child(*label))
                    .child(div().flex_1().min_w_0().child(value.clone()))
            }))
            .children(props.integrity.as_ref().map(|i| i.card(t, cx)))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(button("copy-path", "Copy path", t).on_click(cx.listener(
                        move |_, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(path.clone()))
                        },
                    )))
                    .child(
                        button("close-properties", "Close", t)
                            .bg(rgb(t.active))
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.ops.properties = None;
                                cx.notify();
                            })),
                    ),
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
fn size_label(size: u64) -> String {
    if size < 1024 {
        view::bytes(size)
    } else {
        format!("{} ({size} bytes)", view::bytes(size))
    }
}

#[cfg(test)]
mod tests {
    use super::Workspace;
    use gpui::{Modifiers, MouseButton, TestAppContext};
    use std::fs;
    #[gpui::test]
    fn folder_totals_and_context_properties(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir_all(tmp.path().join("folder/deep")).unwrap();
        fs::write(tmp.path().join("folder/deep/note.txt"), "hello").unwrap();
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(tmp.path().to_owned(), w, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("down alt-enter");
        cx.run_until_parked();
        assert!(cx.debug_bounds("properties").is_some());
        ws.read_with(cx, |s, _| {
            let p = s.ops.properties.as_ref().unwrap();
            assert_eq!(p.path, tmp.path().join("folder"));
            assert!(p.rows.contains(&("Size", "5 B".to_owned())));
            assert!(!s.split);
        });
        cx.simulate_keystrokes("escape");
        let pos = cx.debug_bounds("row-0").unwrap().center();
        cx.simulate_mouse_down(pos, MouseButton::Right, Modifiers::none());
        cx.simulate_mouse_up(pos, MouseButton::Right, Modifiers::none());
        cx.run_until_parked();
        let menu = cx.debug_bounds("menu-Properties").unwrap().center();
        cx.simulate_click(menu, Modifiers::none());
        cx.run_until_parked();
        assert!(cx.debug_bounds("properties").is_some());
        let close = cx.debug_bounds("close-properties").unwrap().center();
        cx.simulate_click(close, Modifiers::none());
        cx.run_until_parked();
        ws.read_with(cx, |s, _| assert!(s.ops.properties.is_none()));
    }
    #[gpui::test]
    fn search_filters_paste_and_nested_selection(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir(tmp.path().join("match")).unwrap();
        fs::write(tmp.path().join("match/match.txt"), "hello").unwrap();
        fs::write(tmp.path().join("other.txt"), "x").unwrap();
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(tmp.path().to_owned(), w, cx));
        cx.run_until_parked();
        let search = cx.debug_bounds("recursive").unwrap().center();
        cx.simulate_click(search, Modifiers::none());
        cx.simulate_keystrokes("m a t c h");
        cx.run_until_parked();
        cx.simulate_keystrokes("ctrl-a ctrl-c");
        ws.read_with(cx, |s, cx| {
            let t = s.panes[0].read(cx).current();
            assert_eq!(t.marked.len(), 2);
            assert_eq!(
                s.ops.clipboard.as_ref().unwrap().0,
                [tmp.path().join("match")]
            );
        });
        cx.update(|_, cx| {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(" ext:txt size:>1".into()))
        });
        cx.simulate_keystrokes("ctrl-v");
        cx.run_until_parked();
        ws.read_with(cx, |s, cx| {
            let t = s.panes[0].read(cx).current();
            assert_eq!(t.visible.len(), 1);
            assert_eq!(t.listing.entries[t.visible[0]].name, "match.txt");
        });
        assert!(!tmp.path().join("Copy of match").exists());
    }

    #[gpui::test]
    fn recursive_search_sort_and_exit(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir(tmp.path().join("docs")).unwrap();
        fs::write(tmp.path().join("docs/a.txt"), "longer").unwrap();
        fs::write(tmp.path().join("b.txt"), "hi").unwrap();
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(tmp.path().to_owned(), w, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("ctrl-f t x t");
        cx.run_until_parked();
        ws.read_with(cx, |s, cx| {
            let t = s.panes[0].read(cx).current();
            assert!(t.recursive && !t.busy);
            assert_eq!(t.visible.len(), 2);
        });
        cx.simulate_keystrokes("down");
        for pos in [1, 0] {
            let sort = cx.debug_bounds("sort-Size").unwrap().center();
            cx.simulate_click(sort, Modifiers::none());
            cx.run_until_parked();
            ws.read_with(cx, |s, cx| {
                let t = s.panes[0].read(cx).current();
                assert_eq!(t.selected, Some(pos));
                assert_eq!(t.selected_paths(), [tmp.path().join("docs/a.txt")]);
            });
        }
        cx.simulate_keystrokes("ctrl-t ctrl-1 escape");
        cx.run_until_parked();
        ws.read_with(cx, |s, cx| {
            let t = s.panes[0].read(cx).current();
            assert!(!t.recursive && t.query.is_empty());
            assert_eq!(t.listing.entries[t.visible[0]].name, "docs");
        });
    }
}
