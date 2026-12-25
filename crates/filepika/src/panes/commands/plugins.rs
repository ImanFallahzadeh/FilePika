use super::*;
use filepika_core::operations::plugins::{self, Item, Kind, Plugin, Preview};

pub(super) struct Dialog {
    items: Arc<Vec<Item>>,
    available: Vec<Plugin>,
    folder: Option<PathBuf>,
    warning: String,
    preview: Option<Preview>,
    message: String,
    token: Arc<()>,
    discovery: Arc<()>,
}

impl Dialog {
    pub(super) fn card(&self, t: Palette, cx: &mut Context<Workspace>) -> Div {
        let mut list = div().id("plugin-list").max_h(px(135.)).overflow_y_scroll();
        for (i, plugin) in self.available.iter().enumerate() {
            let kind = match plugin.kind {
                Kind::Rename => "Rename",
                Kind::Report => "Report",
            };
            list = list.child(
                div()
                    .id(("plugin", i))
                    .debug_selector(move || format!("plugin-{i}"))
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded_md()
                    .h(px(32.))
                    .px_2()
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(t.hover)))
                    .child(div().text_color(rgb(t.accent)).w(px(74.)).child(kind))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .child(plugin.title.clone()),
                    )
                    .child("Preview")
                    .on_click(cx.listener(move |s, _, _, cx| s.preview_plugin(i, cx))),
            );
        }
        let mut card=div().flex().flex_col().gap_2().w(px(620.)).max_h(relative(0.96)).p_4().rounded_xl().shadow_lg().bg(rgb(t.canvas)).text_sm()
            .child(div().flex().items_center().justify_between()
                .child(div().text_lg().font_weight(FontWeight::BOLD).child(format!("Plugins · {} selected",self.items.len())))
                .child(button("plugins-folder","Open plugins folder",t).on_click(cx.listener(|s,_,_,cx|s.plugins_folder(cx))))
                .child(button("plugins-close","Close",t).on_click(cx.listener(|s,_,_,cx|{s.ops.plugins=None;cx.notify();}))))
            .child(div().text_xs().text_color(rgb(t.muted)).child("Add trusted .report.rhai or .rename.rhai files and reopen Plugins. Scripts receive names, file sizes, item numbers and folder flags."))
            .when(!self.warning.is_empty(),|s|s.child(div().text_color(rgb(t.error)).child(self.warning.clone())))
            .child(list)
            .child(div().text_color(rgb(t.accent)).child(self.message.clone()));
        if let Some(preview) = &self.preview {
            card = card.child(
                div()
                    .id("plugin-result")
                    .max_h(px(180.))
                    .overflow_y_scroll()
                    .children(
                        preview
                            .lines
                            .iter()
                            .map(|line| div().text_sm().py_1().child(line.clone())),
                    ),
            );
            if !preview.jobs.is_empty() {
                card = card.child(
                    button("plugins-apply", "Apply renames", t)
                        .bg(rgb(t.active))
                        .on_click(cx.listener(|s, _, _, cx| {
                            if s.ops.running.is_some() {
                                return;
                            }
                            if let Some(preview) = s.ops.plugins.take().and_then(|d| d.preview) {
                                s.start(preview.jobs, false, cx);
                            }
                        })),
                );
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

impl Workspace {
    pub(super) fn open_plugins(&mut self, cx: &mut Context<Self>) {
        if self.ops.running.is_some() {
            return;
        }
        let tab = self.panes[self.active].read(cx).current();
        if archive_source(tab.history.current(), cx).is_some() {
            return;
        }
        let items = tab
            .selected_entries()
            .into_iter()
            .map(|e| Item {
                path: e.path.clone(),
                folder: e.folder,
                bytes: e.size,
            })
            .collect();
        let folder = if cfg!(test) {
            None
        } else {
            dirs::config_dir().map(|p| p.join("FilePika/plugins"))
        };
        let token = Arc::new(());
        self.ops.plugins = Some(Dialog {
            items: Arc::new(items),
            available: plugins::bundled(),
            folder: folder.clone(),
            warning: String::new(),
            message: String::new(),
            preview: None,
            token: Arc::new(()),
            discovery: token.clone(),
        });
        cx.notify();
        if let Some(dir) = folder {
            let task = cx.background_spawn(async move { plugins::discover(&dir) });
            cx.spawn(async move |this, cx| {
                let result = task.await;
                let _ = this.update(cx, |s, cx| {
                    if let Some(d) = &mut s.ops.plugins
                        && Arc::ptr_eq(&token, &d.discovery)
                    {
                        match result {
                            Ok(custom) => d.available.extend(custom),
                            Err(e) => d.warning = e.to_string(),
                        }
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }

    fn plugins_folder(&mut self, cx: &mut Context<Self>) {
        let Some(d) = &mut self.ops.plugins else {
            return;
        };
        if let Some(folder) = d.folder.clone() {
            match std::fs::create_dir_all(&folder) {
                Ok(()) => {
                    self.ops.plugins = None;
                    self.panes[self.active].update(cx, |b, cx| b.new_tab(folder, cx));
                }
                Err(e) => d.warning = e.to_string(),
            }
        } else {
            d.warning = "No local configuration folder.".into();
        }
        cx.notify();
    }

    fn preview_plugin(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(d) = &mut self.ops.plugins else {
            return;
        };
        let Some(plugin) = d.available.get(i).cloned() else {
            return;
        };
        let items = d.items.clone();
        let token = Arc::new(());
        d.token = token.clone();
        d.preview = None;
        d.message = "Loading preview…".into();
        cx.notify();
        let task =
            cx.background_spawn(async move { (plugin.title.clone(), plugin.preview(&items)) });
        cx.spawn(async move |this, cx| {
            let (name, result) = task.await;
            let _ = this.update(cx, |s, cx| {
                if let Some(d) = &mut s.ops.plugins
                    && Arc::ptr_eq(&d.token, &token)
                {
                    match result {
                        Ok(preview) => {
                            d.message = format!("{name} · {} results", preview.lines.len());
                            d.preview = Some(preview);
                        }
                        Err(e) => d.message = e,
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::Workspace;
    use gpui::{Modifiers, TestAppContext};
    use std::fs;

    #[gpui::test]
    fn plugin_requires_apply_and_supports_undo(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("notes.txt");
        fs::write(&source, "sample").unwrap();
        let (_, cx) = cx.add_window_view(|w, cx| Workspace::new(tmp.path().into(), w, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("ctrl-a ctrl-shift-p p l u g i n s enter");
        cx.run_until_parked();
        for id in ["plugin-0", "plugin-1", "plugins-apply"] {
            assert!(source.exists());
            let point = cx
                .debug_bounds(id)
                .unwrap_or_else(|| panic!("Missing {id}"))
                .center();
            cx.simulate_click(point, Modifiers::none());
            cx.run_until_parked();
            if id == "plugin-0" {
                assert!(cx.debug_bounds("plugins-apply").is_none());
            }
        }
        assert!(tmp.path().join("1-notes.txt").exists());
        cx.simulate_keystrokes("ctrl-z");
        cx.run_until_parked();
        assert_eq!(fs::read_to_string(source).unwrap(), "sample");
    }
}
