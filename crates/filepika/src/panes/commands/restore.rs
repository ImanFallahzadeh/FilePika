use super::*;
use crate::recovery::{self, Config, Home, Version, bin};
use std::io;

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Bin,
    Versions,
    Plans,
}
#[derive(Clone, Copy)]
enum RecoveryOp {
    Refresh,
    Connect,
    Snapshot,
    Toggle,
    Schedule,
    Run,
    Stop,
    Restore,
    Preview,
    Delete,
    EmptyBin,
    Cleanup(u64),
    Old,
}
#[derive(Default)]
struct Data {
    bin: Vec<bin::Item>,
    versions: Vec<Version>,
    cfg: Config,
    warnings: Vec<String>,
}
pub(super) struct Panel {
    source: Option<PathBuf>,
    page: Page,
    data: Data,
    minutes: u64,
    selected: Option<usize>,
    all: bool,
    busy: bool,
    message: String,
    error: bool,
    confirm: Option<(RecoveryOp, String)>,
    scroll: UniformListScrollHandle,
}
impl Data {
    fn load(page: Page, source: Option<&PathBuf>) -> io::Result<Self> {
        if page == Page::Bin {
            return Ok(Self {
                bin: bin::list()?,
                cfg: Home::new()?.config()?,
                ..Self::default()
            });
        }
        let (cfg, mut versions, warnings) = Home::new()?.list()?;
        if let Some(path) = source {
            versions.retain(|v| v.source.starts_with(path));
        }
        Ok(Self {
            cfg,
            versions,
            warnings,
            ..Self::default()
        })
    }
}

impl Workspace {
    #[cfg(not(test))]
    pub(in crate::panes) fn schedule_backups(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                let Ok(enabled) = this.read_with(cx, |s, cx| {
                    !cx.global::<Settings>().private
                        && s.ops.running.is_none()
                        && s.ops.cleanup.is_none()
                        && !s.ops.recovery.as_ref().is_some_and(|p| p.busy)
                }) else {
                    break;
                };
                if enabled {
                    let result = cx.background_spawn(async { Home::new()?.run(None) }).await;
                    if let Err(e) = result {
                        eprintln!("Automatic backup: {e}");
                    }
                }
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(60))
                    .await;
            }
        })
        .detach();
    }
    pub(in crate::panes) fn open_recovery(&mut self, versions: bool, cx: &mut Context<Self>) {
        self.ops.menu = None;
        let paths = self.panes[self.active].read(cx).current().selected_paths();
        let source = match paths.as_slice() {
            [path] if archive_source(path, cx).is_none() => Some(path.clone()),
            _ => None,
        };
        self.ops.recovery = Some(Panel {
            source,
            page: if versions { Page::Versions } else { Page::Bin },
            data: Data::default(),
            minutes: 60,
            selected: None,
            all: !versions,
            busy: false,
            message: String::new(),
            error: false,
            confirm: None,
            scroll: UniformListScrollHandle::new(),
        });
        self.recover(RecoveryOp::Refresh, None, cx);
    }
    pub(super) fn close_recovery(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = &mut self.ops.recovery
            && !p.busy
            && p.confirm.take().is_none()
        {
            self.ops.recovery = None;
        }
        cx.notify();
    }
    fn choose_recovery_folder(&mut self, action: RecoveryOp, cx: &mut Context<Self>) {
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(
                match action {
                    RecoveryOp::Schedule => "Use as backup destination",
                    RecoveryOp::Connect => "Open FilePika Backups",
                    _ => "Restore here",
                }
                .into(),
            ),
        });
        if let Some(p) = &mut self.ops.recovery {
            p.busy = true;
            cx.notify();
        }
        cx.spawn(async move |this, cx| {
            let result = picker.await;
            let _ = this.update(cx, |s, cx| {
                let Some(p) = &mut s.ops.recovery else { return };
                p.busy = false;
                match result {
                    Ok(Ok(Some(paths))) if !paths.is_empty() => {
                        s.recover(action, Some(paths[0].clone()), cx)
                    }
                    Ok(Err(e)) => {
                        p.message = e.to_string();
                        p.error = true;
                    }
                    _ => (),
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn recover(&mut self, action: RecoveryOp, folder: Option<PathBuf>, cx: &mut Context<Self>) {
        use RecoveryOp::*;
        let Some(p) = &mut self.ops.recovery else {
            return;
        };
        if p.busy {
            return;
        }
        let page = p.page;
        if matches!(action, Connect) {
            p.all = true;
        }
        let source = p.source.clone();
        let filter = if !p.all { source.clone() } else { None };
        let minutes = p.minutes;
        let selected = p.selected;
        let version = selected.and_then(|i| p.data.versions.get(i)).cloned();
        let item = selected.and_then(|i| p.data.bin.get(i)).cloned();
        let plan = selected.and_then(|i| p.data.cfg.plans.get(i)).cloned();
        let purge = match action {
            EmptyBin => p.data.bin.clone(),
            Old => p
                .data
                .bin
                .iter()
                .filter(|i| i.expired(30))
                .cloned()
                .collect(),
            Delete => item.clone().into_iter().collect(),
            _ => vec![],
        };
        p.busy = true;
        p.error = false;
        p.message = "Working…".into();
        p.confirm = None;
        cx.notify();
        let task = cx.background_spawn(async move {
            let missing = || io::Error::other("Select an item first.");
            let run = || -> io::Result<String> {
                Ok(match action {
                    Refresh => String::new(),
                    Cleanup(days) => {
                        Home::new()?.cleanup_after(days)?;
                        "Cleanup preference saved.".into()
                    }
                    Connect => {
                        Home::new()?.connect(folder.ok_or_else(missing)?)?;
                        "Backup connected.".into()
                    }
                    Snapshot => format!(
                        "{} new versions saved.",
                        Home::new()?.snapshot(&source.ok_or_else(missing)?, "Manual")?
                    ),
                    Toggle => {
                        Home::new()?.toggle()?;
                        "Protection updated.".into()
                    }
                    Schedule => {
                        let home = Home::new()?;
                        let source = source.ok_or_else(missing)?;
                        home.schedule(source.clone(), folder.ok_or_else(missing)?, minutes)?;
                        home.run(Some(&source))?;
                        "Schedule saved. See last backup below.".into()
                    }
                    Run => {
                        Home::new()?.run(Some(&plan.ok_or_else(missing)?.source))?;
                        "Check the last run below.".into()
                    }
                    Stop => {
                        Home::new()?.stop(&plan.ok_or_else(missing)?.source)?;
                        "Schedule removed. Existing versions kept.".into()
                    }
                    Preview => {
                        if page == Page::Bin {
                            item.ok_or_else(missing)?.preview()?
                        } else {
                            bin::snippet(&version.ok_or_else(missing)?.payload())?
                        }
                    }
                    Restore => {
                        let output = if page == Page::Bin {
                            item.ok_or_else(missing)?.restore(folder)?
                        } else {
                            version.ok_or_else(missing)?.restore(folder.as_deref())?
                        };
                        format!("Restored · {}", output.display())
                    }
                    Delete if page == Page::Versions => {
                        version.ok_or_else(missing)?.remove()?;
                        "Version deleted.".into()
                    }
                    Delete | EmptyBin | Old => {
                        bin::purge(&purge)?;
                        format!("Permanently removed {} items.", purge.len())
                    }
                })
            };
            let result = run();
            let fresh = (!matches!(action, Preview)).then(|| Data::load(page, filter.as_ref()));
            (result, fresh)
        });
        cx.spawn(async move |this, cx| {
            let (result, fresh) = task.await;
            let _ = this.update(cx, |s, cx| {
                let Some(p) = &mut s.ops.recovery else { return };
                p.busy = false;
                p.error = result.is_err();
                let refresh = matches!(action, Restore) && result.is_ok();
                p.message = result.unwrap_or_else(|e| e.to_string());
                if let Some(fresh) = fresh {
                    p.scroll = UniformListScrollHandle::new();
                    p.selected = None;
                    match fresh {
                        Ok(data) => p.data = data,
                        Err(e) => {
                            p.data = Data::default();
                            p.error = true;
                            p.message.push_str(&format!(" {e}"));
                        }
                    }
                }
                if refresh {
                    for pane in &s.panes {
                        pane.update(cx, |b, cx| b.refresh(cx));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Panel {
    fn row(&self, i: usize) -> Option<(String, String)> {
        Some(match self.page {
            Page::Bin => {
                let item = self.data.bin.get(i)?;
                (item.label(), item.time())
            }
            Page::Versions => {
                let v = self.data.versions.get(i)?;
                (
                    v.source.display().to_string(),
                    format!(
                        "{}  ·  {}  ·  {}",
                        recovery::date(v.created / 1_000_000_000),
                        crate::view::bytes(v.size),
                        v.reason
                    ),
                )
            }
            Page::Plans => {
                let p = self.data.cfg.plans.get(i)?;
                (
                    p.source.display().to_string(),
                    format!(
                        "Every {} min  ·  {}  ·  {}",
                        p.minutes,
                        if p.last == 0 {
                            "Pending".into()
                        } else {
                            recovery::date(p.last)
                        },
                        p.status
                    ),
                )
            }
        })
    }
    fn confirm_delete(&mut self, action: RecoveryOp) {
        if let RecoveryOp::Cleanup(days) = action {
            let scope = if cfg!(target_os = "macos") {
                "items FilePika tracks in Home Trash"
            } else {
                "items in the system trash, including items deleted by other apps"
            };
            self.confirm = Some((
                action,
                format!(
                    "Automatically delete {scope} permanently after {days} days? Only items trashed after enabling this setting qualify. FilePika checks daily while running. This cannot be undone."
                ),
            ));
            return;
        }
        let name = match action {
            RecoveryOp::EmptyBin => format!("all {} listed trash items", self.data.bin.len()),
            RecoveryOp::Old => format!(
                "{} trash items older than 30 days",
                self.data.bin.iter().filter(|t| t.expired(30)).count()
            ),
            RecoveryOp::Delete => {
                let Some((path, when)) = self.selected.and_then(|i| self.row(i)) else {
                    return;
                };
                format!("{path} · {when}")
            }
            _ => return,
        };
        self.confirm = Some((
            action,
            format!("Permanently delete {name}? This cannot be undone."),
        ));
    }
    pub(super) fn card(&self, t: Palette, cx: &mut Context<Workspace>) -> Div {
        use Page::*;
        use RecoveryOp::*;
        let private = cx.global::<Settings>().private;
        let note = |s: String| div().text_xs().text_color(rgb(t.muted)).child(s);
        let mut card = div()
            .w(px(740.))
            .bg(rgb(t.canvas))
            .text_sm()
            .rounded_xl()
            .flex()
            .flex_col()
            .gap_3()
            .p_5()
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(div().flex_1().text_lg().child("Recovery Center"))
                    .when(!self.busy, |d| {
                        d.child(
                            button(
                                "recovery-close",
                                if self.confirm.is_some() {
                                    "Cancel"
                                } else {
                                    "Close"
                                },
                                t,
                            )
                            .on_click(cx.listener(|s, _, _, cx| s.close_recovery(cx))),
                        )
                    }),
            );
        if let Some((action, text)) = &self.confirm {
            let action = *action;
            card = card
                .child(div().text_color(rgb(t.error)).child(text.clone()))
                .child(
                    button(
                        "recovery-confirm",
                        if matches!(action, Cleanup(_)) {
                            "Enable automatic deletion"
                        } else {
                            "Delete permanently"
                        },
                        t,
                    )
                    .bg(rgb(t.surface))
                    .text_color(rgb(t.error))
                    .on_click(cx.listener(move |s, _, _, cx| s.recover(action, None, cx))),
                );
        } else if self.busy {
            card = card.child("Working…");
        } else {
            let mut tabs = div().flex().gap_1();
            for (label, page) in [
                ("Recycle Bin", Bin),
                ("File versions", Versions),
                ("Automatic backup", Plans),
            ] {
                tabs = tabs.child(
                    button(label, label, t)
                        .bg(rgb(if self.page == page {
                            t.active
                        } else {
                            t.surface
                        }))
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if let Some(p) = &mut s.ops.recovery {
                                p.page = page;
                                s.recover(Refresh, None, cx);
                            }
                        })),
                );
            }
            card = card.child(
                tabs.child(
                    button("recovery-reload", "Refresh", t)
                        .on_click(cx.listener(|s, _, _, cx| s.recover(Refresh, None, cx))),
                ),
            );
            let mut actions = div().flex().flex_wrap().gap_1();
            let count = match self.page {
                Bin => self.data.bin.len(),
                Versions => self.data.versions.len(),
                Plans => self.data.cfg.plans.len(),
            };
            let mut controls: Vec<(&'static str, RecoveryOp)> = vec![];
            if self.page == Bin {
                card=card.child(note(if cfg!(target_os="macos"){"Home Trash · Dates are approximate. Use Restore to… when the original folder is unknown."}else{"System trash · Restore to the original folder or choose a different destination."}.into()));
                if count > 0 {
                    controls.push(("Empty bin…", EmptyBin));
                }
                if self.data.bin.iter().any(|t| t.expired(30)) {
                    controls.push(("Clean 30+ days…", Old));
                }
                let mut cleanup = div().flex().items_center().gap_1().text_xs();
                if let Some(policy) = &self.data.cfg.cleanup {
                    cleanup =
                        cleanup
                            .child(format!(
                                "Auto-clean after {} days{}",
                                policy.days,
                                if private { " · paused" } else { "" }
                            ))
                            .child(button("disable-cleanup", "Turn off", t).on_click(
                                cx.listener(|s, _, _, cx| s.recover(Cleanup(0), None, cx)),
                            ));
                } else if !private {
                    cleanup = cleanup.child("Auto-clean off");
                    for (label, days) in [("After 30 days…", 30), ("After 90 days…", 90)] {
                        cleanup = cleanup.child(button(label, label, t).on_click(cx.listener(
                            move |s, _, _, cx| {
                                if let Some(p) = &mut s.ops.recovery {
                                    p.confirm_delete(Cleanup(days));
                                    cx.notify();
                                }
                            },
                        )));
                    }
                }
                card = card.child(cleanup);
            } else {
                card=card.child(note(self.source.as_ref().map(|p|format!("Selection · {}",p.display())).unwrap_or_else(||"Select one local file or folder before opening Recovery Center to create a backup.".into())).truncate());
                if private {
                    card = card.child(note(
                        "Recording is off · Automatic backups and replace protection are paused."
                            .into(),
                    ));
                }
                if self.page == Versions {
                    actions = actions.child(button("recover-open", "Open backup…", t).on_click(
                        cx.listener(|s, _, _, cx| s.choose_recovery_folder(Connect, cx)),
                    ));
                    card=card.child(note("Snapshots are unencrypted local copies. Restore keeps both files if the name is taken.".into()));
                    if self.source.is_some() {
                        controls.push(("Save version", Snapshot));
                        actions = actions.child(
                            button(
                                "version-scope",
                                if self.all {
                                    "Selected only"
                                } else {
                                    "Show all"
                                },
                                t,
                            )
                            .on_click(cx.listener(|s, _, _, cx| {
                                if let Some(p) = &mut s.ops.recovery {
                                    p.all = !p.all;
                                    s.recover(Refresh, None, cx);
                                }
                            })),
                        );
                    }
                    if !private {
                        controls.push((
                            if self.data.cfg.protect {
                                "Before replace · On"
                            } else {
                                "Before replace · Off"
                            },
                            Toggle,
                        ));
                    }
                } else {
                    card=card.child(note("Back up changed files, including hidden files, while FilePika runs. Choose a separate trusted drive. Copies are unencrypted.".into()));
                    if self.source.is_some() && !private {
                        let mut row = div().flex().gap_1().items_center().child("Every");
                        for (label, m) in [("5 min", 5), ("Hourly", 60), ("Daily", 1440)] {
                            row = row.child(
                                button(label, label, t)
                                    .bg(rgb(if self.minutes == m {
                                        t.active
                                    } else {
                                        t.surface
                                    }))
                                    .on_click(cx.listener(move |s, _, _, cx| {
                                        if let Some(p) = &mut s.ops.recovery {
                                            p.minutes = m;
                                            cx.notify();
                                        }
                                    })),
                            );
                        }
                        card = card.child(row.child(
                            button("backup-create", "Choose destination & start…", t).on_click(
                                cx.listener(|s, _, _, cx| s.choose_recovery_folder(Schedule, cx)),
                            ),
                        ));
                    }
                }
                if let Some(w) = self.data.warnings.first() {
                    card = card.child(div().text_xs().text_color(rgb(t.error)).child(w.clone()));
                }
            }
            if count == 0 {
                card = card.child(div().p_4().bg(rgb(t.surface)).child(match self.page {
                    Bin => "Trash is empty.",
                    Versions => "No saved versions in this view.",
                    Plans => "No backup schedules.",
                }));
            } else {
                let rows = cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                    let Some(p) = &s.ops.recovery else {
                        return vec![];
                    };
                    range
                        .filter_map(|i| {
                            let (path, desc) = p.row(i)?;
                            Some(
                                div()
                                    .id(("recovery-row", i))
                                    .debug_selector(|| format!("recovery-row-{i}"))
                                    .flex()
                                    .flex_col()
                                    .h(px(50.))
                                    .px_2()
                                    .justify_center()
                                    .cursor_pointer()
                                    .bg(rgb(if p.selected == Some(i) {
                                        t.active
                                    } else {
                                        t.surface
                                    }))
                                    .hover(move |el| el.bg(rgb(t.hover)))
                                    .child(div().truncate().child(path))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(t.muted))
                                            .truncate()
                                            .child(desc),
                                    )
                                    .on_click(cx.listener(move |s, _, _, cx| {
                                        if let Some(p) = &mut s.ops.recovery {
                                            p.selected = Some(i);
                                            p.error = false;
                                            p.message = match p.page {
                                                Plans => p
                                                    .data
                                                    .cfg
                                                    .plans
                                                    .get(i)
                                                    .map(|plan| {
                                                        format!(
                                                            "{} → {} · {}",
                                                            plan.source.display(),
                                                            plan.store.display(),
                                                            plan.status
                                                        )
                                                    })
                                                    .unwrap_or_default(),
                                                Versions => p
                                                    .data
                                                    .versions
                                                    .get(i)
                                                    .map(|v| {
                                                        format!(
                                                            "{} · {}",
                                                            v.source.display(),
                                                            v.folder.display()
                                                        )
                                                    })
                                                    .unwrap_or_default(),
                                                Bin => p
                                                    .data
                                                    .bin
                                                    .get(i)
                                                    .map(|v| v.label())
                                                    .unwrap_or_default(),
                                            };
                                            cx.notify();
                                        }
                                    })),
                            )
                        })
                        .collect::<Vec<_>>()
                });
                card = card.child(
                    uniform_list("recovery-list", count, rows)
                        .track_scroll(&self.scroll)
                        .h(px(250.))
                        .w_full(),
                );
            }
            if let Some(i) = self.selected {
                if self.page == Plans {
                    if !private {
                        controls.push(("Run now", Run));
                    }
                    controls.push(("Stop schedule", Stop));
                } else {
                    controls.push(("Preview", Preview));
                    if self.page == Versions
                        || self
                            .data
                            .bin
                            .get(i)
                            .is_some_and(|v| v.entry.original_parent.is_absolute())
                    {
                        controls.push(("Restore", Restore));
                    }
                    actions = actions.child(button("recover-to", "Restore to…", t).on_click(
                        cx.listener(|s, _, _, cx| s.choose_recovery_folder(Restore, cx)),
                    ));
                    if self.page == Versions
                        && let Some(v) = self.data.versions.get(i)
                    {
                        let paths = [v.payload(), v.source.clone()];
                        actions = actions.child(
                            button("recovery-compare", "Compare to current", t).on_click(
                                cx.listener(move |s, _, _, cx| s.open_diff(paths.clone(), cx)),
                            ),
                        );
                    }
                    controls.push(("Delete…", Delete));
                }
            }
            for (label, action) in controls {
                let dangerous = matches!(action, Delete | Old | EmptyBin);
                actions = actions.child(
                    button(label, label, t)
                        .bg(rgb(t.surface))
                        .when(dangerous, |b| b.text_color(rgb(t.error)))
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if dangerous {
                                if let Some(p) = &mut s.ops.recovery {
                                    p.confirm_delete(action);
                                    cx.notify();
                                }
                            } else {
                                s.recover(action, None, cx);
                            }
                        })),
                );
            }
            card = card.child(actions);
            if !self.message.is_empty() {
                card = card.child(
                    div()
                        .id("recovery-message")
                        .max_h(px(110.))
                        .overflow_y_scroll()
                        .text_xs()
                        .text_color(rgb(if self.error { t.error } else { t.muted }))
                        .child(self.message.clone()),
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
            .child(
                div()
                    .id("recovery-scroll")
                    .max_h(relative(0.95))
                    .overflow_y_scroll()
                    .child(card),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{Page, RecoveryOp, Workspace};
    use gpui::TestAppContext;
    #[gpui::test]
    fn recovery_center_selection_and_cancel(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("note.txt");
        std::fs::write(&file, "test").unwrap();
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(tmp.path().into(), w, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("down");
        cx.run_until_parked();
        ws.update(cx, |s, cx| s.open_recovery(true, cx));
        cx.run_until_parked();
        ws.update(cx, |s, cx| {
            let p = s.ops.recovery.as_mut().unwrap();
            assert_eq!(p.source.as_ref(), Some(&file));
            assert!(p.page == Page::Versions && !p.all && !p.busy);
            p.confirm_delete(RecoveryOp::Cleanup(30));
            cx.notify();
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("recovery-confirm").is_some());
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        ws.read_with(cx, |s, _| {
            assert!(s.ops.recovery.as_ref().unwrap().confirm.is_none())
        });
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        ws.read_with(cx, |s, _| assert!(s.ops.recovery.is_none()));
    }
}
