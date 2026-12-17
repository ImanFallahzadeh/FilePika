use super::*;
mod commands;

pub(super) enum PaneEvent {
    Toggle,
    Switch,
    OpenOther(PathBuf),
    Menu(Point<Pixels>),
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
    panes: Vec<Entity<Browser>>,
    active: usize,
    split: bool,
}

impl Workspace {
    pub fn new(path: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut workspace = Self {
            ops: Default::default(),
            panes: Vec::new(),
            active: 0,
            split: false,
        };
        workspace.add_pane(path, window, cx);
        workspace
    }

    fn add_pane(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let pane = cx.new(|cx| Browser::new(path, window, cx));
        cx.subscribe_in(&pane, window, Self::handle_event).detach();
        cx.observe(&pane, |workspace, source, cx| {
            if workspace.panes[workspace.active] == source {
                let theme = source.read(cx).theme;
                for other in &workspace.panes {
                    if other.read(cx).theme != theme {
                        other.update(cx, |b, cx| {
                            b.theme = theme;
                            cx.notify()
                        });
                    }
                }
                cx.notify();
            }
        })
        .detach();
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
            PaneEvent::Menu(pos) => {
                self.focus_pane(index, window, cx);
                self.show_menu(*pos, cx);
            }
            PaneEvent::DropFiles {
                paths,
                destination,
                moving,
            } => {
                self.drop_files(paths, destination, *moving, cx);
            }
            PaneEvent::Switch if self.split => self.focus_pane(1 - index, window, cx),
            PaneEvent::Switch => (),
            PaneEvent::Toggle | PaneEvent::OpenOther(_) => {
                let destination = match event {
                    PaneEvent::OpenOther(path) => Some(path.clone()),
                    _ => None,
                };
                self.split = destination.is_some() || !self.split;
                let target = if destination.is_some() {
                    1 - index
                } else {
                    index
                };
                let theme = source.read(cx).theme;
                if self.panes.len() == 1 {
                    let path = destination
                        .unwrap_or_else(|| source.read(cx).current().history.current().to_owned());
                    self.add_pane(path, window, cx);
                } else if let Some(path) = destination {
                    self.panes[target].update(cx, |b, cx| b.visit(path, cx));
                }
                for pane in &self.panes {
                    pane.update(cx, |b, cx| {
                        b.split = self.split;
                        b.theme = theme;
                        cx.notify()
                    });
                }
                self.focus_pane(target, window, cx);
            }
        }
    }
}
impl Workspace {
    fn content(&self, cx: &mut Context<Self>) -> Div {
        let active = &self.panes[self.active];
        let palette = active.read(cx).theme.palette();
        let mut root = div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .text_sm()
            .bg(rgb(palette.canvas))
            .text_color(rgb(palette.text));
        if !self.split {
            return root.child(active.clone());
        }
        root = root.child(active.update(cx, |b, cx| b.sidebar(palette, cx)));
        for (i, pane) in self.panes.iter().enumerate() {
            let focused = i == self.active;
            root = root.child(
                div()
                    .id(("pane", i))
                    .debug_selector(|| format!("pane-{i}"))
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_hidden()
                    .border_t_2()
                    .border_color(rgb(if focused {
                        palette.accent
                    } else {
                        palette.line
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |s, _, window, cx| {
                            if s.active != i {
                                s.focus_pane(i, window, cx);
                            }
                        }),
                    )
                    .child(pane.clone()),
            );
            if i == 0 {
                root = root.child(
                    div()
                        .w(px(1.))
                        .h_full()
                        .flex_shrink_0()
                        .bg(rgb(palette.line)),
                );
            }
        }
        root
    }
}
impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = self.panes[self.active].read(cx).theme.palette();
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
            .when_some(self.context_menu(window, palette, cx), |el, menu| {
                el.child(menu)
            })
            .when_some(self.dialog(palette, cx), |root, dialog| root.child(dialog))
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
