use super::*;
use crate::{
    settings::{Accent, Startup},
    theme::{Palette, Theme},
};

#[derive(Default)]
pub(super) struct Panel {
    page: &'static str,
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
        self.preferences = Some(Panel {
            page: "appearance",
            ..Default::default()
        });
        cx.notify();
    }
    fn save_preferences(&mut self, new: Settings, cx: &mut Context<Self>) {
        let result = new.apply(cx);
        if cx.global::<Settings>().private {
            self.pause_contents();
        }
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
        for (id, title) in [
            ("appearance", "Appearance"),
            ("browsing", "Browsing"),
            ("updates", "Updates"),
            #[cfg(windows)]
            ("windows", "Windows"),
        ] {
            if id == "windows" && updater::packaged() {
                continue;
            }
            pages = pages.child(
                chip(id, id == panel.page, t)
                    .child(title)
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if let Some(p) = &mut s.preferences {
                            p.page = id;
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
        if panel.page == "windows" {
            #[cfg(windows)]
            {
                use crate::windows_shell::{self, Mode};
                body = body.child(
                    div()
                        .font_weight(FontWeight::BOLD)
                        .child("System integration"),
                );
                match windows_shell::current() {
                    Ok(active) => {
                        for (id, label, mode) in [
                            ("shell-off", "Off · Restore previous settings", Mode::Off),
                            ("shell-menu", "Right-click · Open in FilePika", Mode::Menu),
                            (
                                "shell-default",
                                "Default · Open folders and drives in FilePika",
                                Mode::Default,
                            ),
                        ] {
                            body = body.child(
                                chip(id, active == Some(mode), t).child(label).on_click(
                                    cx.listener(move |s, _, _, cx| {
                                        if let Some(panel) = &mut s.preferences {
                                            panel.error = windows_shell::apply(mode)
                                                .err()
                                                .map(|e| e.to_string());
                                        }
                                        cx.notify();
                                    }),
                                ),
                            );
                        }
                        let hint = if active.is_none() {
                            "Folders and drives have different settings. Select a mode to apply it to both."
                        } else {
                            "Default adds the menu and opens FilePika at Windows sign-in. System folders stay with Explorer."
                        };
                        body = body.child(div().text_sm().child(hint));
                        match windows_shell::shortcut::enabled() {
                            Ok(enabled) => {
                                let mut shortcut = row("Win+E · Start listener at sign-in");
                                for (id, label, on) in [
                                    ("win-e-off", "Explorer", false),
                                    ("win-e-on", "FilePika", true),
                                ] {
                                    shortcut = shortcut.child(
                                        chip(id, enabled == on, t).child(label).on_click(
                                            cx.listener(move |s, _, _, cx| {
                                                if let Some(panel) = &mut s.preferences {
                                                    panel.error = windows_shell::shortcut::set(on)
                                                        .err()
                                                        .map(|e| e.to_string());
                                                }
                                                cx.notify();
                                            }),
                                        ),
                                    );
                                }
                                body = body.child(shortcut);
                            }
                            Err(e) => body = body.child(div().text_sm().child(e.to_string())),
                        }
                    }
                    Err(e) => body = body.child(div().text_sm().child(e.to_string())),
                }
            }
        } else if panel.page == "updates" && updater::packaged() {
            let version = format!("FilePika v{}", updater::CURRENT);
            body = body
                .child(div().font_weight(FontWeight::BOLD).child(version))
                .child(div().text_sm().child(
                    "Microsoft Store manages updates. Open the Store to check for updates.",
                ));
        } else if panel.page == "updates" {
            choices!(
                "Check at startup and every 6 hours",
                disable_updates,
                [("updates-on", "On", false), ("updates-off", "Off", true)]
            );
            if !prefs.disable_updates {
                choices!(
                    "Install signed updates automatically",
                    auto_install_updates,
                    [
                        ("auto-install-on", "On", true),
                        ("auto-install-off", "Off", false)
                    ]
                );
            }
            body = body.child(self.update_controls(t, cx));
        } else if panel.page == "browsing" {
            choices!(
                "Restore tabs and panes",
                restore_session,
                [("session-off", "Off", false), ("session-on", "On", true)]
            );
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
                "Record recents and file history",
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
            if panel.page == "windows" {
                "For this Windows account only. Uninstalling restores previous defaults."
            } else if panel.page == "updates" && updater::packaged() {
                "This installation does not check GitHub for updates."
            } else if panel.page == "updates" {
                "Ed25519 signature required. Updates keep a backup and apply on next launch."
            } else if panel.page == "browsing" {
                "Restore saves folder paths locally. Start in applies when no session is available."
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
                    .when(panel.page != "windows", |bar| {
                        bar.child(
                            chip("defaults", false, t)
                                .child("Reset to defaults")
                                .on_click(cx.listener(|s, _, _, cx| {
                                    s.save_preferences(Settings::default(), cx)
                                })),
                        )
                    })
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

use crate::updater::{self, Update};

#[derive(Default)]
pub(super) enum Updates {
    #[default]
    Idle,
    Checking,
    Current,
    Available(Update),
    Installing(String),
    Installed(String),
    Error(String),
}

impl Updates {
    pub(super) fn badge(&self) -> Option<&'static str> {
        match self {
            Self::Available(_) => Some("Update"),
            Self::Installing(_) => Some("Updating…"),
            Self::Installed(_) => Some("Reopen app"),
            _ => None,
        }
    }
}

impl Workspace {
    pub(super) fn schedule_updates(&mut self, cx: &mut Context<Self>) {
        if !cx.global::<Settings>().disable_updates {
            self.start_update_check(true, cx);
        }
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(6 * 3600))
                    .await;
                if this
                    .update(cx, |s, cx| {
                        if !cx.global::<Settings>().disable_updates {
                            s.start_update_check(true, cx);
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    pub(super) fn open_updates(&mut self, cx: &mut Context<Self>) {
        self.preferences = Some(Panel {
            page: "updates",
            ..Default::default()
        });
        if matches!(
            self.updates,
            Updates::Idle | Updates::Error(_) | Updates::Current
        ) {
            self.check_updates(cx);
        }
        cx.notify();
    }

    pub(super) fn check_updates(&mut self, cx: &mut Context<Self>) {
        self.start_update_check(false, cx);
    }

    fn start_update_check(&mut self, automatic: bool, cx: &mut Context<Self>) {
        if updater::packaged() {
            return;
        }
        if matches!(
            self.updates,
            Updates::Installing(_) | Updates::Checking | Updates::Installed(_)
        ) {
            return;
        }
        self.updates = Updates::Checking;
        let task = cx.background_spawn(async { updater::check() });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |s, cx| {
                s.updates = match result {
                    Ok(Some(update)) => Updates::Available(update),
                    Ok(None) => Updates::Current,
                    Err(e) => Updates::Error(format!("Check failed. {e}")),
                };
                if automatic
                    && auto_install(cx.global::<Settings>())
                    && matches!(s.updates, Updates::Available(_))
                {
                    s.install_update(true, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn install_update(&mut self, automatic: bool, cx: &mut Context<Self>) {
        let Updates::Available(update) = &self.updates else {
            return;
        };
        let update = update.clone();
        let version = update.version.to_string();
        self.updates = Updates::Installing("Preparing update…".into());
        let download = update.clone();
        let (tx, rx) = async_channel::unbounded();
        let task = cx.background_spawn(async move {
            updater::stage(&download, |event| {
                let _ = tx.try_send(event);
            })
        });
        cx.spawn(async move |this, cx| {
            while let Ok(event) = rx.recv().await {
                let _ = this.update(cx, |s, cx| {
                    use updater::Progress::*;
                    s.updates = Updates::Installing(match event {
                        Receiving(done, size) => format!(
                            "Downloading · {}% · {} of {}",
                            u128::from(done) * 100 / u128::from(size),
                            view::bytes(done),
                            view::bytes(size)
                        ),
                        Waiting(attempt, seconds) => {
                            format!("Connection interrupted. Retry {attempt} in {seconds}s…")
                        }
                        Verifying => "Verifying package and preparing installation…".into(),
                    });
                    cx.notify();
                });
            }
            let staged = task.await;
            let _ = this.update(cx, |s, cx| {
                if automatic && !auto_install(cx.global::<Settings>()) {
                    s.updates = Updates::Available(update);
                    cx.notify();
                    return;
                }
                s.updates = match staged.and_then(|package| package.install()) {
                    Ok(()) => Updates::Installed(version),
                    Err(e) => Updates::Error(format!("Update failed. {e}")),
                };
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn update_controls(&self, t: Palette, cx: &mut Context<Self>) -> Div {
        let mut actions = div().flex().gap_2();
        let status = match &self.updates {
            Updates::Idle => "Check GitHub for a newer version.".into(),
            Updates::Checking => "Checking GitHub…".into(),
            Updates::Current => "FilePika is up to date.".into(),
            Updates::Available(update) => format!(
                "v{} available · {} · Signature verified",
                update.version,
                view::bytes(update.size)
            ),
            Updates::Installing(status) => status.clone(),
            Updates::Installed(version) => {
                format!("v{version} installed. Close and reopen FilePika to use it.")
            }
            Updates::Error(e) => e.clone(),
        };
        if matches!(self.updates, Updates::Available(_)) && updater::official() {
            actions = actions.child(
                chip("install-update", true, t)
                    .child("Download and install")
                    .on_click(cx.listener(|s, _, _, cx| s.install_update(false, cx))),
            );
        } else if !matches!(
            self.updates,
            Updates::Checking | Updates::Installing(_) | Updates::Installed(_)
        ) {
            actions = actions.child(
                chip("check-updates", true, t)
                    .child("Check now")
                    .on_click(cx.listener(|s, _, _, cx| s.check_updates(cx))),
            );
        }
        actions = actions.child(
            chip("release-page", false, t)
                .child("GitHub Releases")
                .on_click(cx.listener(|_, _, _, cx| cx.open_url(updater::RELEASES))),
        );
        let edition = if cfg!(bundled_media) {
            "Media"
        } else {
            "Standard"
        };
        let label = if updater::official() {
            "Installed"
        } else {
            "Development build · automatic installation disabled"
        };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded_md()
            .bg(rgb(t.rail))
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(t.muted))
                    .child(format!("{label} · {edition} · v{}", updater::CURRENT)),
            )
            .child(
                div()
                    .text_sm()
                    .max_h(px(62.))
                    .id("update-status")
                    .overflow_y_scroll()
                    .text_color(rgb(if matches!(self.updates, Updates::Error(_)) {
                        t.error
                    } else {
                        t.text
                    }))
                    .child(status),
            )
            .child(actions)
    }
}

fn auto_install(settings: &Settings) -> bool {
    settings.auto_install_updates && !settings.disable_updates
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
    #[cfg(windows)]
    #[gpui::test]
    fn portable_copy_cannot_claim_windows_defaults(cx: &mut TestAppContext) {
        let folder = tempfile::tempdir().unwrap();
        let (_, cx) = cx.add_window_view(|w, cx| Workspace::new(folder.path().to_owned(), w, cx));
        cx.run_until_parked();
        click(cx, "settings");
        click(cx, "windows");
        assert!(cx.debug_bounds("shell-default").is_none());
        assert!(cx.debug_bounds("win-e-on").is_none());
        assert!(cx.debug_bounds("defaults").is_none());
        click(cx, "settings-done");
    }
    #[gpui::test]
    fn updates_settings_and_manual_check_controls(cx: &mut TestAppContext) {
        let folder = tempfile::tempdir().unwrap();
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(folder.path().to_owned(), w, cx));
        cx.run_until_parked();
        click(cx, "settings");
        click(cx, "updates");
        assert!(cx.debug_bounds("check-updates").is_some());
        assert!(cx.debug_bounds("release-page").is_some());
        ws.read_with(cx, |_, cx| {
            assert!(!super::auto_install(cx.global::<Settings>()))
        });
        click(cx, "auto-install-on");
        ws.read_with(cx, |_, cx| {
            assert!(super::auto_install(cx.global::<Settings>()))
        });
        click(cx, "updates-off");
        ws.read_with(cx, |_, cx| {
            assert!(!super::auto_install(cx.global::<Settings>()))
        });
        assert!(cx.debug_bounds("auto-install-on").is_none());
        ws.read_with(cx, |_, cx| assert!(cx.global::<Settings>().disable_updates));
        click(cx, "updates-on");
        ws.read_with(cx, |_, cx| {
            assert!(!cx.global::<Settings>().disable_updates)
        });
        click(cx, "settings-done");
        assert!(cx.debug_bounds("check-updates").is_none());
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
