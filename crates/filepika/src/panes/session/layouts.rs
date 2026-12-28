use super::*;
use crate::theme::Palette;
use commands::{Prompt, button, field};
use std::collections::BTreeMap;

#[derive(Default, Serialize, Deserialize)]
struct Layouts {
    workspaces: BTreeMap<String, Session>,
    groups: BTreeMap<String, Session>,
}

impl Layouts {
    fn read(dir: &Path) -> io::Result<Self> {
        match fs::read(dir.join("workspaces.json")) {
            Ok(data) => Ok(serde_json::from_slice(&data)?),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(err) => Err(err),
        }
    }

    fn save(&self, dir: &Path) -> io::Result<()> {
        fs::create_dir_all(dir)?;
        let file = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer(file.as_file(), self)?;
        file.as_file().sync_all()?;
        file.persist(dir.join("workspaces.json"))?;
        Ok(())
    }

    fn entries(&mut self, group: bool) -> &mut BTreeMap<String, Session> {
        if group {
            &mut self.groups
        } else {
            &mut self.workspaces
        }
    }
}

pub(in crate::panes) struct Manager {
    dir: io::Result<PathBuf>,
    layouts: Layouts,
    group: bool,
    name: Prompt,
    confirm: Option<(String, bool)>,
    message: String,
}

impl Manager {
    fn new(dir: io::Result<PathBuf>) -> Self {
        let mut message = String::new();
        let layouts = dir
            .as_ref()
            .map_err(ToString::to_string)
            .and_then(|path| Layouts::read(path).map_err(|e| e.to_string()))
            .unwrap_or_else(|error| {
                message = error;
                Layouts::default()
            });
        Self {
            dir,
            layouts,
            group: false,
            name: field(String::new()),
            confirm: None,
            message,
        }
    }

    fn change(&mut self, name: String, snapshot: Option<Session>) -> io::Result<()> {
        if name.is_empty() || name.chars().count() > 48 || name.chars().any(char::is_control) {
            return Err(io::Error::other("Enter a name of 1–48 characters."));
        }
        let dir = self
            .dir
            .as_ref()
            .map_err(|e| io::Error::other(e.to_string()))?;
        let mut layouts = Layouts::read(dir)?;
        let entries = layouts.entries(self.group);
        let deleting = snapshot.is_none();
        if entries.contains_key(&name) && self.confirm.as_ref() != Some(&(name.clone(), deleting)) {
            self.message = if deleting {
                format!("Click Delete again to remove “{name}”.")
            } else {
                format!("Click Save again to replace “{name}”.")
            };
            self.confirm = Some((name, deleting));
            return Ok(());
        }
        if let Some(layout) = snapshot {
            if layout.panes.iter().all(|pane| pane.tabs.is_empty()) {
                return Err(io::Error::other("No folder tabs to save."));
            }
            entries.insert(name, layout);
        } else {
            entries.remove(&name);
        }
        layouts.save(dir)?;
        self.layouts = layouts;
        self.confirm = None;
        self.message = if deleting { "Removed." } else { "Saved." }.into();
        self.name = field(String::new());
        Ok(())
    }
}

impl Workspace {
    pub(in crate::panes) fn open_layouts(&mut self, cx: &mut Context<Self>) {
        self.layouts = Some(Manager::new(Settings::directory()));
        cx.notify();
    }

    fn save_layout(&mut self, cx: &mut Context<Self>) {
        let mut snapshot = self.snapshot(cx);
        let Some(m) = &mut self.layouts else { return };
        let name = m.name.text.trim().to_owned();
        if m.group {
            let pane = snapshot.panes.remove(snapshot.active);
            snapshot = Session {
                panes: vec![pane],
                active: 0,
                split: false,
                quad: false,
            };
        }
        if let Err(e) = m.change(name, Some(snapshot)) {
            m.message = e.to_string();
        }
        cx.notify();
    }

    fn open_layout(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(m) = &mut self.layouts else { return };
        let Some(mut layout) = m
            .layouts
            .entries(m.group)
            .get(name)
            .cloned()
            .and_then(Session::available)
        else {
            m.message = "None of these folders are available.".into();
            cx.notify();
            return;
        };
        if m.group {
            let mut pane = layout.panes.remove(0);
            for tab in &mut pane.tabs {
                tab.group = Some(name.to_owned());
            }
            self.panes[self.active].update(cx, |b, cx| b.append_saved(pane, cx));
            self.focus_pane(self.active, window, cx);
        } else {
            self.restore(layout, window, cx);
        }
        self.layouts = None;
        cx.notify();
    }

    pub(in crate::panes) fn layout_keys(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let Some(m) = &mut self.layouts else { return };
        match e.keystroke.key.as_str() {
            "escape" | "f12" if !e.is_held => self.layouts = None,
            "enter" if !e.is_held => self.save_layout(cx),
            "enter" | "escape" | "f12" => {}
            _ => {
                m.confirm = None;
                m.message.clear();
                m.name.edit(&e.keystroke, cx);
            }
        }
        cx.notify();
    }

    pub(in crate::panes) fn layout_card(
        &self,
        m: &Manager,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut header = div().flex().gap_1().items_center();
        for (group, id, label) in [
            (false, "layouts-workspaces", "Workspaces"),
            (true, "layouts-groups", "Named tab groups"),
        ] {
            header = header.child(
                button(id, label, t)
                    .when(group == m.group, |b| {
                        b.bg(rgb(t.surface)).text_color(rgb(t.accent))
                    })
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if let Some(m) = &mut s.layouts {
                            m.group = group;
                            m.confirm = None;
                            m.message.clear();
                        }
                        cx.notify();
                    })),
            );
        }
        header = header
            .child(div().flex_1())
            .child(
                button("layouts-close", "Close", t).on_click(cx.listener(|s, _, _, cx| {
                    s.layouts = None;
                    cx.notify();
                })),
            );
        let entries = if m.group {
            &m.layouts.groups
        } else {
            &m.layouts.workspaces
        };
        let mut list = div().id("layout-list").h(px(178.)).overflow_y_scroll();
        if entries.is_empty() {
            list = list.child(div().text_color(rgb(t.muted)).child("Nothing saved yet."));
        }
        for (i, (name, layout)) in entries.iter().enumerate() {
            let open = name.clone();
            let delete = name.clone();
            let count: usize = layout.panes.iter().map(|p| p.tabs.len()).sum();
            let description = if layout.split && layout.quad {
                "Four panes"
            } else if layout.split {
                "Split"
            } else if m.group {
                "Group"
            } else {
                "Single pane"
            };
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .h(px(42.))
                    .border_b_1()
                    .border_color(rgb(t.line))
                    .child(div().flex_1().min_w_0().truncate().child(name.clone()))
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(t.muted))
                            .child(format!("{description} · {count} tabs")),
                    )
                    .child(
                        div()
                            .id(("layout-open", i))
                            .px_2()
                            .cursor_pointer()
                            .text_color(rgb(t.accent))
                            .child(if m.group { "Add tabs" } else { "Restore" })
                            .on_click(cx.listener(move |s, _, window, cx| {
                                s.open_layout(&open, window, cx)
                            })),
                    )
                    .child(
                        div()
                            .id(("layout-delete", i))
                            .px_2()
                            .cursor_pointer()
                            .text_color(rgb(t.error))
                            .child("Delete")
                            .on_click(cx.listener(move |s, _, _, cx| {
                                if let Some(m) = &mut s.layouts
                                    && let Err(e) = m.change(delete.clone(), None)
                                {
                                    m.message = e.to_string();
                                }
                                cx.notify();
                            })),
                    ),
            );
        }
        let card = div()
            .w(px(600.))
            .p_4()
            .rounded_xl()
            .shadow_lg()
            .border_1()
            .border_color(rgb(t.line))
            .bg(rgb(t.canvas))
            .flex()
            .flex_col()
            .gap_2()
            .child(header)
            .child(div().text_sm().child(if m.group {
                "Name this pane’s tabs. Add tabs opens a group alongside your current tabs."
            } else {
                "Name the current layout. Restore replaces both panes and their tabs."
            }))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .items_center()
                    .child(div().flex_1().min_w_0().child(m.name.input(t)))
                    .child(
                        button("layout-save", "Save", t)
                            .bg(rgb(t.surface))
                            .on_click(cx.listener(|s, _, _, cx| s.save_layout(cx))),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .truncate()
                    .text_color(rgb(t.accent))
                    .child(m.message.clone()),
            )
            .child(list);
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
    use super::{Layouts, Manager, Sort, Workspace, field};
    use gpui::TestAppContext;

    #[gpui::test]
    fn layouts_and_groups_round_trip_independently(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_owned();
        let (app, cx) = cx.add_window_view(|window, cx| Workspace::new(root.clone(), window, cx));
        cx.simulate_keystrokes("ctrl-t f12");
        cx.run_until_parked();
        assert!(cx.debug_bounds("layout-save").is_some());
        app.update(cx, |s, cx| {
            s.panes[0].update(cx, |b, _| {
                b.current_mut().sort = Sort::Size;
                b.current_mut().descending = true;
            });
            s.layouts = Some(Manager::new(Ok(root.clone())));
            for group in [true, false] {
                let m = s.layouts.as_mut().unwrap();
                m.name = field("Project".into());
                m.group = group;
                s.save_layout(cx);
            }
        });
        cx.simulate_keystrokes("escape f6");
        cx.run_until_parked();
        cx.update(|window, cx| {
            app.update(cx, |s, cx| {
                assert!(s.split);
                s.layouts = Some(Manager::new(Ok(root.clone())));
                s.open_layout("Project", window, cx);
                assert_eq!(s.panes.len(), 1);
                assert!(!s.split);
                let mut manager = Manager::new(Ok(root.clone()));
                manager.group = true;
                s.layouts = Some(manager);
                s.open_layout("Project", window, cx);
            })
        });
        cx.run_until_parked();
        app.read_with(cx, |s, cx| {
            let b = s.panes[0].read(cx);
            assert_eq!(b.tabs.len(), 4);
            assert_eq!(b.active, 3);
            assert_eq!(b.tabs[1].group, None);
            assert_eq!(b.current().group.as_deref(), Some("Project"));
            assert_eq!(b.current().sort, Sort::Size);
            assert!(b.current().descending);
        });
        let mut m = Manager::new(Ok(root.clone()));
        m.change("Project".into(), None).unwrap();
        assert!(m.confirm.is_some());
        m.change("Project".into(), None).unwrap();
        let data = Layouts::read(&root).unwrap();
        assert!(data.workspaces.is_empty());
        assert!(data.groups.contains_key("Project"));
    }
}
