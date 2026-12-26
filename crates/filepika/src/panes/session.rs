use super::*;
use serde::{Deserialize, Serialize};
use std::{fs, io, path::Path};

#[derive(Clone, Serialize, Deserialize)]
struct Session {
    panes: Vec<SavedPane>,
    active: usize,
    split: bool,
}
#[derive(Clone, Serialize, Deserialize)]
struct SavedPane {
    tabs: Vec<SavedTab>,
    active: usize,
}
#[derive(Clone, Serialize, Deserialize)]
struct SavedTab {
    path: PathBuf,
    grid: bool,
    preview: bool,
    hidden: bool,
    zoom: usize,
    #[serde(default)]
    group: Option<String>,
    #[serde(default)]
    sort: String,
    #[serde(default)]
    descending: bool,
}

impl Session {
    fn save(&self, dir: &Path) -> io::Result<()> {
        fs::create_dir_all(dir)?;
        let file = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer(file.as_file(), self)?;
        file.as_file().sync_all()?;
        file.persist(dir.join("session.json"))?;
        Ok(())
    }

    fn read(dir: &Path) -> Option<Self> {
        let bytes = fs::read(dir.join("session.json")).ok()?;
        let session: Self = serde_json::from_slice(&bytes).ok()?;
        session.available()
    }

    fn available(self) -> Option<Self> {
        let mut session = self;
        if !(1..=2).contains(&session.panes.len()) {
            return None;
        }
        for pane in &mut session.panes {
            let mut active = pane.active;
            let mut index = 0;
            pane.tabs.retain(|tab| {
                let keep = tab.path.is_absolute() && tab.path.is_dir();
                if !keep && index < pane.active {
                    active -= 1;
                }
                index += 1;
                keep
            });
            pane.active = active.min(pane.tabs.len().saturating_sub(1));
        }
        session.panes.retain(|pane| !pane.tabs.is_empty());
        if session.panes.is_empty() {
            return None;
        }
        session.active = session.active.min(session.panes.len() - 1);
        session.split &= session.panes.len() == 2;
        Some(session)
    }
}

impl Browser {
    fn append_saved(&mut self, pane: SavedPane, cx: &mut Context<Self>) {
        let start = self.tabs.len();
        for saved in pane.tabs {
            let mut tab = Tab::new(self.next_id, saved.path, cx);
            self.next_id += 1;
            tab.grid = saved.grid;
            tab.preview = saved.preview;
            tab.hidden = saved.hidden;
            tab.group = saved.group;
            tab.sort = [Sort::Kind, Sort::Modified, Sort::Size]
                .into_iter()
                .find(|sort| sort.label() == saved.sort)
                .unwrap_or_default();
            tab.descending = saved.descending;
            tab.icon_zoom = saved.zoom.min(view::ICON_SCALES.len() - 1);
            self.tabs.push(tab);
        }
        self.active = start + pane.active;
        for index in start..self.tabs.len() {
            self.load_at(index, cx);
        }
    }
}

mod layouts;
pub(super) use layouts::Manager;

impl Workspace {
    fn snapshot(&self, cx: &App) -> Session {
        let panes = self
            .panes
            .iter()
            .map(|entity| {
                let browser = entity.read(cx);
                let mut active = 0;
                let mut tabs = Vec::new();
                for (i, tab) in browser.tabs.iter().enumerate() {
                    let path = tab.history.current();
                    if i == browser.active {
                        active = tabs.len();
                    }
                    if archive_source(path, cx).is_some() || path.to_str().is_none() {
                        continue;
                    }
                    tabs.push(SavedTab {
                        path: path.to_owned(),
                        grid: tab.grid,
                        preview: tab.preview,
                        hidden: tab.hidden,
                        zoom: tab.icon_zoom,
                        group: tab.group.clone(),
                        sort: tab.sort.label().into(),
                        descending: tab.descending,
                    });
                }
                SavedPane { tabs, active }
            })
            .collect();
        Session {
            panes,
            active: self.active,
            split: self.split,
        }
    }

    fn restore(&mut self, session: Session, window: &mut Window, cx: &mut Context<Self>) {
        self.panes.truncate(session.panes.len());
        self.split = session.split;
        for (i, pane) in session.panes.into_iter().enumerate() {
            if i == self.panes.len() {
                self.add_pane(pane.tabs[0].path.clone(), window, cx);
            }
            self.panes[i].update(cx, |b, cx| {
                b.split = self.split;
                b.tabs.clear();
                b.append_saved(pane, cx);
            });
        }
        self.focus_pane(session.active, window, cx);
    }

    fn save_session(&self, cx: &App) {
        if cx.global::<Settings>().restore_session
            && let Err(error) = Settings::directory().and_then(|dir| self.snapshot(cx).save(&dir))
        {
            eprintln!("Failed to save session: {error}");
        }
    }

    pub(crate) fn setup_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if cx.global::<Settings>().restore_session
            && let Ok(dir) = Settings::directory()
            && let Some(session) = Session::read(&dir)
        {
            self.restore(session, window, cx);
        }
        cx.on_release(|s, cx| s.save_session(cx)).detach();
        cx.on_app_quit(|s, cx| {
            s.save_session(cx);
            std::future::ready(())
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{Session, Workspace, fs};
    use gpui::TestAppContext;

    #[gpui::test]
    fn session_round_trip(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_owned();
        let (app, cx) = cx.add_window_view(|w, cx| Workspace::new(root.clone(), w, cx));
        cx.simulate_keystrokes("f6 tab ctrl-t ctrl-g ctrl-h");
        cx.run_until_parked();
        let mut session = app.read_with(cx, |s, cx| s.snapshot(cx));
        assert!(session.split);
        assert_eq!(session.active, 1);
        let right = &mut session.panes[1];
        assert_eq!(right.tabs.len(), 2);
        right.tabs[0].path = root.join("deleted");
        right.tabs[1].zoom = 5;
        session.save(&root).unwrap();
        let saved = Session::read(&root).unwrap();
        assert_eq!(saved.panes[1].active, 0);
        cx.update(|window, cx| app.update(cx, |s, cx| s.restore(saved, window, cx)));
        cx.run_until_parked();
        app.read_with(cx, |s, cx| {
            assert!(s.split);
            assert_eq!(s.active, 1);
            let right = s.panes[1].read(cx);
            assert_eq!(right.tabs.len(), 1);
            assert!(right.current().grid && right.current().hidden);
            assert_eq!(right.current().icon_zoom, 5);
            assert_eq!(right.current().history.current(), root);
        });
        fs::write(root.join("session.json"), "{").unwrap();
        assert!(Session::read(&root).is_none());
    }
}
