use super::*;
mod commands;
mod dashboard;
mod preferences;
mod session;

pub(super) enum PaneEvent {
    ThisPc,
    InstantSearch,
    FileHistory,
    Recovery,
    Automation,
    Smart(String),
    Archive(PathBuf),
    Vault(PathBuf),
    Network,
    Share(Option<Vec<PathBuf>>),
    Settings,
    Toggle,
    Quad,
    Previous,
    Switch,
    OpenOther(PathBuf),
    Menu(Point<Pixels>),
    Import(Vec<PathBuf>, PathBuf),
    DropFiles {
        paths: Vec<PathBuf>,
        destination: PathBuf,
        moving: bool,
    },
}
impl EventEmitter<PaneEvent> for Browser {}

// Each pane owns a Browser entity, including its tabs and pending I/O.
// Collapsing the split hides the inactive entity without dropping its state.
pub(super) struct Workspace {
    ops: commands::Operations,
    layouts: Option<session::Manager>,
    preferences: Option<preferences::Panel>,
    updates: preferences::Updates,
    panes: Vec<Entity<Browser>>,
    active: usize,
    split: bool,
    quad: bool,
    dashboard: bool,
}

impl Workspace {
    pub fn new(path: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut workspace = Self {
            ops: Default::default(),
            layouts: None,
            preferences: None,
            updates: Default::default(),
            panes: Vec::new(),
            active: 0,
            split: false,
            quad: false,
            dashboard: false,
        };
        workspace.add_pane(path, window, cx);
        workspace.setup_background(window, cx);
        #[cfg(not(test))]
        workspace.schedule_backups(cx);
        if crate::updater::official() {
            workspace.schedule_updates(cx);
        }
        workspace
    }

    fn add_pane(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let pane = cx.new(|cx| Browser::new(path, window, cx));
        cx.subscribe_in(&pane, window, Self::handle_event).detach();
        cx.observe(&pane, |_, _, cx| cx.notify()).detach();
        self.panes.push(pane);
    }

    fn focus_pane(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.active = index;
        let handle = self.panes[index].read(cx).focus.clone();
        window.focus(&handle, cx);
        cx.notify();
    }

    fn handle_event(
        &mut self,
        source: &Entity<Browser>,
        event: &PaneEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self.panes.iter().position(|p| p == source) else {
            return;
        };
        match event {
            PaneEvent::Smart(query) => self.open_smart(query.clone(), cx),
            PaneEvent::Recovery => self.open_recovery(false, cx),
            PaneEvent::FileHistory => self.open_activity(cx),
            PaneEvent::Automation => self.open_rules(cx),
            PaneEvent::InstantSearch => self.open_instant(cx),
            PaneEvent::ThisPc => {
                self.dashboard = true;
                source.update(cx, |b, cx| b.scan_drives(cx));
                cx.notify();
            }
            PaneEvent::Network => self.open_network(cx),
            PaneEvent::Share(paths) => {
                self.focus_pane(index, window, cx);
                self.open_share(paths.clone(), cx);
            }
            PaneEvent::Settings => self.open_preferences(cx),
            PaneEvent::Vault(path) => {
                self.focus_pane(index, window, cx);
                self.vault_from(Some(path.clone()), cx);
            }
            PaneEvent::Archive(path) => {
                self.focus_pane(index, window, cx);
                self.browse_archive(path.clone(), cx);
            }
            PaneEvent::Menu(pos) => {
                self.focus_pane(index, window, cx);
                self.show_menu(*pos, cx);
            }
            PaneEvent::Import(paths, parent) => self.import_files(paths, parent, cx),
            PaneEvent::DropFiles {
                paths,
                destination,
                moving,
            } => {
                self.drop_files(paths, destination, *moving, cx);
            }
            PaneEvent::Switch | PaneEvent::Previous if self.split => {
                let visible = self.visible_panes();
                let step = if matches!(event, PaneEvent::Previous) {
                    visible.len() - 1
                } else {
                    1
                };
                self.focus_pane(
                    visible.start + (index - visible.start + step) % visible.len(),
                    window,
                    cx,
                );
            }
            PaneEvent::Switch | PaneEvent::Previous => (),
            PaneEvent::Quad | PaneEvent::Toggle | PaneEvent::OpenOther(_) => {
                let mut target = index;
                match event {
                    PaneEvent::Quad => {
                        self.quad = !(self.split && self.quad);
                        self.split = true;
                    }
                    PaneEvent::OpenOther(_) => {
                        self.split = true;
                        target = index ^ 1;
                    }
                    _ => self.split = !self.split,
                }
                let path = source.read(cx).current().history.current().to_owned();
                let count = if self.quad { 4 } else { 2 };
                while self.panes.len() < count {
                    self.add_pane(path.clone(), window, cx);
                }
                if let PaneEvent::OpenOther(path) = event {
                    self.panes[target].update(cx, |b, cx| b.visit(path.clone(), cx));
                }
                for pane in &self.panes {
                    pane.update(cx, |b, cx| {
                        b.split = self.split;
                        cx.notify();
                    });
                }
                self.focus_pane(target, window, cx);
            }
        }
    }

    fn visible_panes(&self) -> std::ops::Range<usize> {
        if !self.split {
            self.active..self.active + 1
        } else if self.quad {
            0..4
        } else {
            let first = self.active & !1;
            first..first + 2
        }
    }

    fn content(&self, cx: &mut Context<Self>) -> Div {
        let active = &self.panes[self.active];
        let t = cx.global::<Settings>().palette();
        let root = div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .text_sm()
            .bg(rgb(t.canvas))
            .text_color(rgb(t.text));
        if !self.split {
            return root.child(active.clone());
        }
        let mut grid = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .gap(px(1.))
            .bg(rgb(t.line));
        for first in self.visible_panes().step_by(2) {
            let mut row = div().flex().flex_1().min_h_0().w_full().gap(px(1.));
            for i in first..first + 2 {
                let focused = i == self.active;
                let mut cell = div()
                    .id(("pane", i))
                    .debug_selector(|| format!("pane-{i}"))
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_hidden()
                    .bg(rgb(t.canvas))
                    .border_t_2()
                    .border_color(rgb(if focused { t.accent } else { t.line }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |s, _, w, cx| {
                            if s.active != i {
                                s.focus_pane(i, w, cx);
                            }
                        }),
                    );
                if self.quad {
                    let path = self.panes[i]
                        .read(cx)
                        .current()
                        .history
                        .current()
                        .display()
                        .to_string();
                    cell = cell.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_2()
                            .h(px(22.))
                            .flex_shrink_0()
                            .text_xs()
                            .bg(rgb(if focused { t.active } else { t.surface }))
                            .child(
                                div()
                                    .text_color(rgb(t.accent))
                                    .child(format!("Pane {}", i + 1)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .truncate()
                                    .text_color(rgb(t.muted))
                                    .child(path),
                            ),
                    );
                }
                row = row.child(cell.child(div().flex_1().min_h_0().child(self.panes[i].clone())));
            }
            grid = grid.child(row);
        }
        root.child(active.update(cx, |b, cx| b.sidebar(t, cx)))
            .child(grid)
    }
}
impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.global::<Settings>().palette();
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .text_sm()
            .text_color(rgb(palette.text))
            .bg(rgb(palette.canvas))
            .capture_key_down(cx.listener(Self::operation_keys))
            .child(self.command_bar(palette, cx))
            .child(self.content(cx))
            .when_some(self.shelf_card(palette, cx), |el, card| el.child(card))
            .when(self.dashboard, |el| {
                el.child(self.dashboard_card(palette, cx))
            })
            .when_some(self.context_menu(window, palette, cx), |el, menu| {
                el.child(menu)
            })
            .when_some(self.dialog(palette, cx), |root, dialog| root.child(dialog))
            .when_some(self.preferences_panel(palette, cx), |root, panel| {
                root.child(panel)
            })
    }
}

#[cfg(test)]
mod tests {
    use super::Workspace;
    use gpui::{Modifiers, TestAppContext, point, px, size};
    use std::path::PathBuf;

    #[gpui::test]
    fn keyboard_scope_and_restore(cx: &mut TestAppContext) {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let (workspace, cx) = cx.add_window_view(|w, cx| Workspace::new(root.clone(), w, cx));
        cx.simulate_keystrokes("s r c down alt-shift-enter");
        cx.run_until_parked();
        workspace.read_with(cx, |s, cx| {
            assert!(s.split);
            assert_eq!(s.active, 1);
            assert_eq!(
                s.panes[1].read(cx).current().history.current(),
                root.join("src")
            );
            assert_eq!(s.panes[0].read(cx).current().selected, Some(0));
        });
        cx.simulate_keystrokes("ctrl-t v i e w tab ctrl-h");
        cx.run_until_parked();
        workspace.read_with(cx, |s, cx| {
            assert_eq!(s.active, 0);
            let left = s.panes[0].read(cx);
            let right = s.panes[1].read(cx);
            assert_eq!(left.tabs.len(), 1);
            assert!(left.current().hidden);
            assert_eq!(left.current().query, "src");
            assert_eq!(right.tabs.len(), 2);
            assert_eq!(right.current().query, "view");
            assert!(!right.current().hidden);
        });
        cx.simulate_keystrokes("tab f6");
        cx.run_until_parked();
        workspace.read_with(cx, |s, _| {
            assert!(!s.split);
            assert_eq!(s.active, 1)
        });
        cx.simulate_keystrokes("f6 tab ctrl-shift-l");
        cx.run_until_parked();
        workspace.read_with(cx, |s, cx| {
            assert!(s.split);
            assert_eq!(s.active, 0);
            assert_eq!(s.panes[1].read(cx).current().query, "view");
            assert_eq!(s.panes[1].read(cx).theme, s.panes[0].read(cx).theme);
        });
    }

    #[gpui::test]
    fn alt_click_opens_the_folder_in_the_opposite_pane(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_owned();
        std::fs::create_dir(root.join("src")).unwrap();
        let (workspace, cx) = cx.add_window_view(|w, cx| Workspace::new(root.clone(), w, cx));
        let row = cx.debug_bounds("row-0").unwrap().center();
        cx.simulate_click(
            row,
            Modifiers {
                alt: true,
                ..Modifiers::none()
            },
        );
        cx.run_until_parked();
        workspace.read_with(cx, |s, cx| {
            assert_eq!(s.active, 1);
            assert_eq!(s.panes[0].read(cx).current().history.current(), root);
            assert_eq!(
                s.panes[1].read(cx).current().history.current(),
                root.join("src")
            );
        });
        // Project the row position into the left pane and select it without a second click.
        let left = cx.debug_bounds("pane-0").unwrap();
        let row = cx.debug_bounds("row-0").unwrap().center();
        cx.simulate_click(point(left.center().x, row.y), Modifiers::none());
        cx.run_until_parked();
        workspace.read_with(cx, |s, cx| {
            assert_eq!(s.active, 0);
            assert_eq!(s.panes[0].read(cx).current().selected, Some(0));
            assert_eq!(s.panes[1].read(cx).current().selected, None);
        });
    }

    #[gpui::test]
    fn split_button_and_click_focus(cx: &mut TestAppContext) {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let (workspace, cx) = cx.add_window_view(|w, cx| Workspace::new(root.clone(), w, cx));
        cx.simulate_resize(size(px(720.), px(460.)));
        cx.run_until_parked();
        let button = cx.debug_bounds("split").unwrap().center();
        cx.simulate_click(button, Modifiers::none());
        cx.run_until_parked();
        let left = cx.debug_bounds("pane-0").unwrap();
        let right = cx.debug_bounds("pane-1").unwrap();
        assert!(left.right() <= right.left());
        assert!(right.right() <= px(720.));
        cx.simulate_click(
            point(right.center().x, right.bottom() - px(60.)),
            Modifiers::none(),
        );
        cx.simulate_keystrokes("ctrl-t");
        cx.run_until_parked();
        workspace.read_with(cx, |s, cx| {
            assert_eq!(s.active, 1);
            assert_eq!(s.panes[1].read(cx).tabs.len(), 2);
            assert_eq!(s.panes[0].read(cx).tabs.len(), 1);
        });
        let button = cx.debug_bounds("split").unwrap().center();
        cx.simulate_click(button, Modifiers::none());
        cx.run_until_parked();
        workspace.read_with(cx, |s, _| {
            assert!(!s.split);
            assert_eq!(s.active, 1)
        });
    }
}

#[cfg(test)]
mod library_tests {
    use super::{Library, Section, Workspace};
    use crate::library::MAX_RECENT;
    use gpui::{Modifiers, MouseButton, TestAppContext};
    use std::fs;
    #[gpui::test]
    fn shortcuts_restore_search_in_other_pane(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir(tmp.path().join("docs")).unwrap();
        fs::write(tmp.path().join("docs/test.txt"), "hi").unwrap();
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(tmp.path().to_owned(), w, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("ctrl-f t x t");
        cx.run_until_parked();
        cx.simulate_keystrokes("ctrl-d down ctrl-shift-d");
        cx.run_until_parked();
        ws.read_with(cx, |_, cx| {
            let lib = cx.global::<Library>();
            assert_eq!(lib.items(Section::Bookmarks).len(), 1);
            assert_eq!(
                lib.items(Section::Favorites)[0].path,
                tmp.path().join("docs/test.txt")
            );
        });
        cx.simulate_keystrokes("f6 tab");
        cx.run_until_parked();
        let pos = cx.debug_bounds("Bookmarks-0").unwrap().center();
        cx.simulate_click(pos, Modifiers::none());
        cx.run_until_parked();
        ws.read_with(cx, |w, cx| {
            assert_eq!(w.active, 1);
            let tab = w.panes[1].read(cx).current();
            assert_eq!(tab.query, "txt");
            assert!(tab.recursive);
            assert_eq!(tab.visible.len(), 1);
        });
        let remove = cx.debug_bounds("remove-Favorites-0").unwrap().center();
        cx.simulate_click(remove, Modifiers::none());
        cx.run_until_parked();
        ws.read_with(cx, |_, cx| {
            assert!(cx.global::<Library>().items(Section::Favorites).is_empty())
        });
        assert!(tmp.path().join("docs/test.txt").exists());
    }
    #[gpui::test]
    fn recent_records_only_success_and_can_be_cleared(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("a.txt");
        fs::write(&file, "hi").unwrap();
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(tmp.path().to_owned(), w, cx));
        cx.run_until_parked();
        let pane = ws.read_with(cx, |s, _| s.panes[0].clone());
        pane.update(cx, |s, cx| {
            s.launch_with(
                file.clone(),
                |_| Err(std::io::Error::other("mock failure")),
                cx,
            )
        });
        cx.run_until_parked();
        cx.update(|_, cx| {
            assert!(cx.global::<Library>().items(Section::Recent).is_empty());
            for i in 0..MAX_RECENT + 3 {
                Library::record(tmp.path().join(i.to_string()), cx);
            }
            Library::record(file.clone(), cx);
            Library::record(tmp.path().join("another"), cx);
        });
        pane.update(cx, |s, cx| s.launch_with(file.clone(), |_| Ok(()), cx));
        cx.run_until_parked();
        ws.read_with(cx, |_, cx| {
            let list = cx.global::<Library>().items(Section::Recent);
            assert_eq!(list.len(), MAX_RECENT);
            assert_eq!(list[0].path, file);
            assert_eq!(list.iter().filter(|e| e.path == file).count(), 1);
        });
        assert!(cx.debug_bounds("Recent files-4").is_none());
        let expand = cx.debug_bounds("more-recent").unwrap().center();
        cx.simulate_click(expand, Modifiers::none());
        cx.run_until_parked();
        assert!(cx.debug_bounds("Recent files-4").is_some());
        let clear = cx.debug_bounds("clear-recents").unwrap().center();
        cx.simulate_click(clear, Modifiers::none());
        cx.run_until_parked();
        ws.read_with(cx, |_, cx| {
            assert!(cx.global::<Library>().items(Section::Recent).is_empty())
        });
        assert!(file.exists());
    }
    #[gpui::test]
    fn context_favorite_tracks_rename_and_undo(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir(tmp.path().join("old")).unwrap();
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(tmp.path().to_owned(), w, cx));
        cx.run_until_parked();
        let pos = cx.debug_bounds("row-0").unwrap().center();
        cx.simulate_mouse_down(pos, MouseButton::Right, Modifiers::none());
        cx.simulate_mouse_up(pos, MouseButton::Right, Modifiers::none());
        cx.run_until_parked();
        let add = cx.debug_bounds("menu-Add to favorites").unwrap().center();
        cx.simulate_click(add, Modifiers::none());
        cx.run_until_parked();
        for (keys, expected) in [("f2 n e w enter", "new"), ("ctrl-z", "old")] {
            cx.simulate_keystrokes(keys);
            cx.run_until_parked();
            ws.read_with(cx, |_, cx| {
                assert_eq!(
                    cx.global::<Library>().items(Section::Favorites)[0].path,
                    tmp.path().join(expected)
                )
            });
        }
        let fav = cx.debug_bounds("Favorites-0").unwrap().center();
        cx.simulate_click(
            fav,
            Modifiers {
                control: true,
                ..Modifiers::none()
            },
        );
        cx.run_until_parked();
        ws.read_with(cx, |w, cx| {
            let b = w.panes[0].read(cx);
            assert_eq!(b.tabs.len(), 2);
            assert_eq!(b.current().history.current(), tmp.path().join("old"));
        });
    }
}
