use super::*;
use crate::{
    settings::{Accent, Startup},
    theme::{Palette, Theme},
};

#[derive(Default)]
pub(super) struct Panel {
    browsing: bool,
    error: Option<String>,
}
fn chip(id: &'static str, selected: bool, t: Palette) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(|| id.to_owned())
        .flex()
        .items_center()
        .justify_center()
        .gap_1()
        .h(px(30.))
        .px_3()
        .rounded_md()
        .text_sm()
        .bg(rgb(if selected { t.active } else { t.surface }))
        .text_color(rgb(if selected { t.accent } else { t.text }))
        .cursor_pointer()
        .hover(move |el| el.bg(rgb(if selected { t.active } else { t.hover })))
}
fn row(label: &'static str) -> Div {
    div()
        .flex()
        .items_center()
        .gap_1()
        .h(px(38.))
        .child(div().flex_1().child(label))
}
impl Workspace {
    pub(super) fn open_preferences(&mut self, cx: &mut Context<Self>) {
        self.preferences = Some(Panel::default());
        cx.notify();
    }
    fn save_preferences(&mut self, new: Settings, cx: &mut Context<Self>) {
        let result = new.apply(cx);
        if let Some(panel) = &mut self.preferences {
            panel.error = result
                .err()
                .map(|e| format!("Could not save settings: {e}"));
        }
        cx.notify()
    }
    pub(super) fn preferences_panel(&self, t: Palette, cx: &mut Context<Self>) -> Option<Div> {
        let panel = self.preferences.as_ref()?;
        let prefs = *cx.global::<Settings>();
        let mut pages = div().flex().gap_1();
        for (id, title, browsing) in [
            ("appearance", "Appearance", false),
            ("browsing", "Browsing", true),
        ] {
            pages = pages.child(
                chip(id, browsing == panel.browsing, t)
                    .child(title)
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if let Some(p) = &mut s.preferences {
                            p.browsing = browsing;
                            cx.notify()
                        }
                    })),
            );
        }
        let mut body = div().flex().flex_col().gap_1().min_h(px(208.));
        macro_rules! choices {
            ($label:literal,$field:ident,$items:expr) => {{
                let mut line = row($label);
                for (id, label, value) in $items {
                    let next = Settings {
                        $field: value,
                        ..prefs
                    };
                    line =
                        line.child(chip(id, prefs.$field == value, t).child(label).on_click(
                            cx.listener(move |s, _, _, cx| s.save_preferences(next, cx)),
                        ));
                }
                body = body.child(line);
            }};
        }
        if panel.browsing {
            choices!(
                "Start in",
                startup,
                [
                    ("home-start", "Home", Startup::Home),
                    ("downloads-start", "Downloads", Startup::Downloads),
                    ("documents-start", "Documents", Startup::Documents)
                ]
            );
            choices!(
                "New tab view",
                grid,
                [
                    ("default-list", "List", false),
                    ("default-grid", "Grid", true)
                ]
            );
            choices!(
                "Preview in new tabs",
                preview,
                [("preview-off", "Off", false), ("preview-on", "On", true)]
            );
            choices!(
                "Hidden files in new tabs",
                hidden,
                [("hidden-off", "Hide", false), ("hidden-on", "Show", true)]
            );
            choices!(
                "Record recent files",
                private,
                [("recent-off", "Off", true), ("recent-on", "On", false)]
            );
        } else {
            choices!(
                "Theme",
                theme,
                [
                    ("dark-mode", "Dark", Theme::Dark),
                    ("light-mode", "Light", Theme::Light)
                ]
            );
            let mut accents = row("Accent");
            for (id, label, accent) in [
                ("orange", "Orange", Accent::Orange),
                ("blue", "Blue", Accent::Blue),
                ("mint", "Mint", Accent::Mint),
                ("violet", "Violet", Accent::Violet),
            ] {
                let next = Settings { accent, ..prefs };
                accents = accents.child(
                    chip(id, prefs.accent == accent, t)
                        .child(
                            div()
                                .size(px(10.))
                                .rounded_full()
                                .bg(rgb(next.palette().accent)),
                        )
                        .child(label)
                        .on_click(cx.listener(move |s, _, _, cx| s.save_preferences(next, cx))),
                );
            }
            body = body.child(accents);
            choices!(
                "List spacing",
                compact,
                [
                    ("standard", "Standard", false),
                    ("compact", "Compact", true)
                ]
            );
            let mut sample = div()
                .mt_1()
                .p_1()
                .rounded_lg()
                .bg(rgb(t.rail))
                .flex()
                .flex_col();
            for (name, detail, selected) in
                [("Pictures", "Folder", true), ("Notes.txt", "2 KiB", false)]
            {
                sample = sample.child(
                    div()
                        .flex()
                        .items_center()
                        .px_3()
                        .gap_2()
                        .rounded_md()
                        .h(px(if prefs.compact { 34. } else { 42. }))
                        .when(selected, |el| el.bg(rgb(t.active)))
                        .child(
                            div()
                                .rounded_sm()
                                .bg(rgb(if selected { t.accent } else { t.muted }))
                                .w(px(if selected { 16. } else { 12. }))
                                .h(px(if selected { 12. } else { 16. })),
                        )
                        .child(div().flex_1().child(name))
                        .child(div().text_xs().text_color(rgb(t.muted)).child(detail)),
                );
            }
            body = body.child(sample);
        }
        let note = panel.error.clone().unwrap_or_else(|| {
            if panel.browsing {
                "Tab defaults apply to new tabs. Turning off recording keeps existing history."
            } else {
                "Changes are saved automatically and applied to both panes."
            }
            .into()
        });
        let card = div()
            .w(px(554.))
            .p_5()
            .rounded_xl()
            .border_1()
            .border_color(rgb(t.line))
            .shadow_lg()
            .bg(rgb(t.canvas))
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_xl()
                    .font_weight(FontWeight::BOLD)
                    .child("Settings"),
            )
            .child(pages)
            .child(body)
            .child(
                div()
                    .text_xs()
                    .truncate()
                    .text_color(rgb(if panel.error.is_some() {
                        t.error
                    } else {
                        t.muted
                    }))
                    .child(note),
            )
            .child(
                div()
                    .border_t_1()
                    .border_color(rgb(t.line))
                    .pt_3()
                    .flex()
                    .justify_between()
                    .child(
                        chip("defaults", false, t)
                            .child("Reset to defaults")
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.save_preferences(Settings::default(), cx)
                            })),
                    )
                    .child(
                        chip("settings-done", true, t)
                            .child("Done")
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.preferences = None;
                                cx.notify()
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

#[cfg(test)]
mod tests {
    use super::{Accent, Library, Settings, Theme, Workspace};
    use gpui::{Modifiers, TestAppContext, VisualTestContext};
    fn click(cx: &mut VisualTestContext, id: &'static str) {
        let pos = cx
            .debug_bounds(id)
            .unwrap_or_else(|| panic!("missing {id}"))
            .center();
        cx.simulate_click(pos, Modifiers::none());
        cx.run_until_parked();
    }
    #[gpui::test]
    fn live_preferences_and_tab_defaults(cx: &mut TestAppContext) {
        let folder = tempfile::tempdir().unwrap();
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(folder.path().to_owned(), w, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("f6");
        cx.run_until_parked();
        for id in [
            "settings",
            "light-mode",
            "violet",
            "compact",
            "browsing",
            "default-grid",
            "preview-on",
            "hidden-on",
            "recent-off",
            "settings-done",
        ] {
            click(cx, id);
        }
        ws.update(cx, |s, cx| {
            let prefs = *cx.global::<Settings>();
            assert!(prefs.compact && prefs.private);
            assert_eq!(prefs.accent, Accent::Violet);
            for pane in &s.panes {
                assert_eq!(pane.read(cx).theme, Theme::Light);
                assert!(!pane.read(cx).current().grid);
            }
            Library::record(folder.path().join("notes"), cx);
            assert!(
                cx.global::<Library>()
                    .items(crate::Section::Recent)
                    .is_empty()
            );
            s.panes[0].update(cx, |b, cx| {
                b.new_tab(folder.path().to_owned(), cx);
                assert!(b.current().grid && b.current().preview && b.current().hidden);
            });
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("ctrl-,");
        cx.run_until_parked();
        click(cx, "defaults");
        cx.simulate_keystrokes("escape");
        ws.read_with(cx, |s, cx| {
            assert!(s.preferences.is_none());
            assert_eq!(*cx.global::<Settings>(), Settings::default());
            assert!(s.panes[0].read(cx).current().grid);
        });
    }
}
