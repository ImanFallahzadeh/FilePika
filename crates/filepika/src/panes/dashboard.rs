use super::*;

use crate::{
    theme::Palette,
    view::{PLACE_ICONS, bytes, control, icon},
};

impl Workspace {
    fn open_location(
        &mut self,
        path: PathBuf,
        event: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dashboard = false;
        self.panes[self.active].update(cx, |browser, cx| {
            window.focus(&browser.focus, cx);
            if event.modifiers().control || event.modifiers().platform {
                browser.new_tab(path, cx);
            } else {
                browser.visit(path, cx);
            }
        });
        cx.notify();
    }

    pub(super) fn dashboard_card(&self, t: Palette, cx: &mut Context<Self>) -> Div {
        let browser = self.panes[self.active].read(cx);
        let heading = |text: &'static str| {
            div()
                .mt_3()
                .mb_2()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(t.muted))
                .child(text)
        };
        let mut drives = div().flex().flex_wrap().gap_2();
        for (i, drive) in browser.drives.iter().enumerate() {
            let root = drive.root.clone();
            let detail = match drive.space {
                Some((free, total)) => {
                    let used = 1. - free as f32 / total as f32;
                    div()
                        .child(
                            div().rounded_full().bg(rgb(t.line)).h(px(6.)).child(
                                div()
                                    .rounded_full()
                                    .h_full()
                                    .w(relative(used))
                                    .bg(rgb(if used >= 0.9 { t.error } else { t.accent })),
                            ),
                        )
                        .child(div().mt_2().child(format!(
                            "{} free of {}",
                            bytes(free),
                            bytes(total)
                        )))
                }
                None => div().child(root.display().to_string()),
            };
            drives = drives.child(
                div()
                    .id(("pc-drive", i))
                    .debug_selector(move || format!("pc-drive-{i}"))
                    .w(relative(0.48))
                    .p_3()
                    .rounded_lg()
                    .bg(rgb(t.surface))
                    .cursor_pointer()
                    .hover(move |el| el.bg(rgb(t.hover)))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .mb_2()
                            .child(icon("M3 12L6 5H18L21 12V19H3ZM3 12H21M6 16H8", t.accent))
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(drive.label.clone()),
                            ),
                    )
                    .child(detail.text_xs().text_color(rgb(t.muted)))
                    .on_click(
                        cx.listener(move |s, e, w, cx| s.open_location(root.clone(), e, w, cx)),
                    ),
            );
        }
        if browser.drives.is_empty() {
            drives = drives.child(if browser.drive_scan.is_some() {
                "Scanning drives…"
            } else {
                "No drives found"
            });
        }
        let mut folders = div().flex().flex_wrap().gap_2();
        for (name, path) in &browser.places {
            let dest = path.clone();
            let index = match *name {
                "Desktop" => 1,
                "Documents" => 2,
                "Downloads" => 3,
                "Pictures" => 4,
                "Music" => 5,
                "Videos" => 6,
                _ => 0,
            };
            folders = folders.child(
                control(t, name)
                    .bg(rgb(t.surface))
                    .child(icon(PLACE_ICONS[index], t.accent))
                    .child(*name)
                    .on_click(
                        cx.listener(move |s, e, w, cx| s.open_location(dest.clone(), e, w, cx)),
                    ),
            );
        }
        let card =
            div()
                .w(px(620.))
                .max_h(relative(0.9))
                .p_5()
                .shadow_lg()
                .rounded_xl()
                .bg(rgb(t.canvas))
                .border_1()
                .border_color(rgb(t.line))
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .flex_shrink_0()
                        .child(
                            div()
                                .flex_1()
                                .text_xl()
                                .font_weight(FontWeight::BOLD)
                                .child("This PC"),
                        )
                        .child(control(t, "pc-storage").child("Storage Center").on_click(
                            cx.listener(|s, _, _, cx| {
                                s.dashboard = false;
                                s.open_storage(cx);
                            }),
                        ))
                        .child(
                            control(t, "pc-refresh")
                                .child(if browser.drive_scan.is_some() {
                                    "Refreshing…"
                                } else {
                                    "Refresh"
                                })
                                .on_click(cx.listener(|s, _, _, cx| {
                                    s.panes[s.active].update(cx, |b, cx| b.scan_drives(cx))
                                })),
                        )
                        .child(control(t, "pc-close").child("Close").on_click(cx.listener(
                            |s, _, _, cx| {
                                s.dashboard = false;
                                cx.notify();
                            },
                        ))),
                )
                .child(
                    div()
                        .id("pc-scroll")
                        .min_h_0()
                        .overflow_y_scroll()
                        .child(heading("Devices and drives"))
                        .child(drives)
                        .child(heading("Folders"))
                        .child(folders)
                        .child(heading("Network"))
                        .child(
                            control(t, "pc-network")
                                .bg(rgb(t.surface))
                                .child("Network drives and remote connections")
                                .on_click(cx.listener(|s, _, _, cx| {
                                    s.dashboard = false;
                                    s.open_network(cx);
                                })),
                        ),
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
    use super::{Workspace, drives};
    use gpui::{Modifiers, TestAppContext, VisualTestContext};
    #[gpui::test]
    fn dashboard_and_tree_navigation(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_owned();
        let child = root.join("Documents");
        std::fs::create_dir(&child).unwrap();
        std::fs::write(root.join("note.txt"), b"hello").unwrap();
        let (app, cx) = cx.add_window_view(|w, cx| Workspace::new(root.clone(), w, cx));
        cx.run_until_parked();
        let click = |cx: &mut VisualTestContext, id: &'static str| {
            let pos = cx
                .debug_bounds(id)
                .unwrap_or_else(|| panic!("missing {id}"))
                .center();
            cx.simulate_click(pos, Modifiers::none());
            cx.run_until_parked();
        };
        click(cx, "this-pc");
        assert!(app.read_with(cx, |s, _| s.dashboard));
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(!app.read_with(cx, |s, _| s.dashboard));
        let pane = app.read_with(cx, |s, _| s.panes[0].clone());
        let mock = |cx: &mut VisualTestContext| {
            pane.update(cx, |b, cx| {
                b.drives = vec![drives::Drive {
                    root: root.clone(),
                    label: "Test".into(),
                    space: Some((10, 100)),
                }];
                cx.notify();
            });
            cx.run_until_parked();
        };
        mock(cx);
        let toggle = &*format!("expand-{}", root.display()).leak();
        let folder = &*format!("tree-{}", child.display()).leak();
        click(cx, toggle);
        click(cx, folder);
        assert_eq!(
            pane.read_with(cx, |b, _| b.current().history.current().to_owned()),
            child
        );
        click(cx, toggle);
        assert!(cx.debug_bounds(folder).is_none());
        click(cx, "this-pc");
        mock(cx);
        click(cx, "pc-drive-0");
        assert!(!app.read_with(cx, |s, _| s.dashboard));
        assert_eq!(
            pane.read_with(cx, |b, _| b.current().history.current().to_owned()),
            root
        );
    }
}
