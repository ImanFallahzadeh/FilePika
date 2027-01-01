use super::*;
use crate::view::FileDrag;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::Path,
};
mod panel;

#[derive(Serialize, Deserialize)]
struct Shelf {
    name: String,
    paths: Vec<PathBuf>,
}
#[derive(Serialize, Deserialize)]
struct Collection {
    items: Vec<Shelf>,
    active: usize,
}
impl Collection {
    fn load(path: &Path) -> io::Result<Self> {
        let mut data: Self = serde_json::from_reader(fs::File::open(path)?)?;
        if data.items.get(data.active).is_none() {
            return Err(io::Error::other("Invalid shelf index."));
        }
        for item in &mut data.items {
            if !item.paths.is_empty() {
                item.paths = native::normalize(&item.paths)?;
            }
        }
        Ok(data)
    }
    fn save(&self, path: &Path) -> io::Result<()> {
        let dir = path
            .parent()
            .ok_or_else(|| io::Error::other("No settings directory."))?;
        fs::create_dir_all(dir)?;
        let f = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer(f.as_file(), self)?;
        f.as_file().sync_all()?;
        f.persist(path)?;
        Ok(())
    }
}
pub(super) struct State {
    data: Collection,
    history: Vec<native::Files>,
    pub(super) visible: bool,
    showing_history: bool,
    edit: Option<Prompt>,
    message: String,
    store: Option<PathBuf>,
    floating: Option<WeakEntity<panel::Floating>>,
}
impl Default for State {
    fn default() -> Self {
        let mut store = if cfg!(test) {
            None
        } else {
            Settings::directory().ok().map(|d| d.join("shelves.json"))
        };
        let mut message = String::new();
        let loaded = store.as_ref().map(|p| Collection::load(p));
        let data = match loaded {
            Some(Ok(v)) => v,
            other => {
                if let Some(Err(e)) = other
                    && e.kind() != io::ErrorKind::NotFound
                {
                    message = format!("Shelves unavailable. Session only: {e}");
                    store = None;
                }
                Collection {
                    active: 0,
                    items: vec![Shelf {
                        name: "Inbox".into(),
                        paths: vec![],
                    }],
                }
            }
        };
        Self {
            data,
            history: vec![],
            visible: false,
            showing_history: false,
            edit: None,
            message,
            store,
            floating: None,
        }
    }
}
impl State {
    fn current(&self) -> &Shelf {
        &self.data.items[self.data.active]
    }
    fn current_mut(&mut self) -> &mut Shelf {
        &mut self.data.items[self.data.active]
    }
    fn save(&mut self) {
        if let Some(p) = &self.store {
            if let Err(e) = self.data.save(p) {
                self.message = format!("Could not save shelves: {e}");
            }
        } else if !cfg!(test) {
            self.message = "Session only. Check your configuration directory.".into();
        }
    }
    pub(super) fn remember(&mut self, files: &native::Files, cx: &App) {
        if files.0.is_empty() || files.0.iter().any(|p| archive_source(p, cx).is_some()) {
            return;
        }
        self.history.retain(|entry| entry.0 != files.0);
        self.history.insert(0, files.clone());
        self.history.truncate(30);
    }
    pub(super) fn reconcile(
        &mut self,
        moves: &HashMap<PathBuf, PathBuf>,
        removed: &HashSet<PathBuf>,
    ) {
        let update = |paths: &mut Vec<PathBuf>| {
            let mut changed = false;
            paths.retain_mut(|path| {
                if path.ancestors().any(|p| removed.contains(p)) {
                    changed = true;
                    return false;
                }
                if let Some((from, to)) = path.ancestors().find_map(|a| moves.get_key_value(a)) {
                    let rest = path.strip_prefix(from).unwrap();
                    *path = if rest.as_os_str().is_empty() {
                        to.clone()
                    } else {
                        to.join(rest)
                    };
                    changed = true;
                }
                true
            });
            if changed && !paths.is_empty() {
                *paths = native::normalize(paths).unwrap_or_default()
            }
            changed
        };
        let mut changed = false;
        for item in &mut self.data.items {
            changed |= update(&mut item.paths)
        }
        for (paths, _) in &mut self.history {
            update(paths);
        }
        self.history.retain(|(paths, _)| !paths.is_empty());
        if changed {
            self.save()
        }
    }
    pub(super) fn add(&mut self, paths: Vec<PathBuf>, cx: &App) {
        if paths.is_empty() {
            self.message = "Select or drop files first.".into();
            return;
        }
        if paths.iter().any(|p| archive_source(p, cx).is_some()) {
            self.message = "Extract archive items first.".into();
            return;
        }
        let mut combined = self.current().paths.clone();
        combined.extend(paths);
        match native::normalize(&combined) {
            Ok(paths) => {
                self.current_mut().paths = paths;
                self.showing_history = false;
                self.message.clear();
                self.save();
            }
            Err(e) => self.message = e.to_string(),
        }
    }
}
impl Workspace {
    pub(super) fn show_shelf(&mut self, history: bool, cx: &mut Context<Self>) {
        let shelf = &mut self.ops.shelf;
        shelf.visible = true;
        shelf.showing_history = history;
        shelf.edit = None;
        cx.notify();
    }
    pub(super) fn add_selection(&mut self, cx: &mut Context<Self>) {
        let paths = self.panes[self.active].read(cx).current().selected_paths();
        self.show_shelf(false, cx);
        self.ops.shelf.add(paths, cx);
    }
    fn add_clipboard(&mut self, cx: &mut Context<Self>) {
        let shelf = &mut self.ops.shelf;
        match self.ops.system.paste(&self.ops.clipboard) {
            Ok(Some(files)) => {
                shelf.remember(&files, cx);
                shelf.add(files.0, cx);
            }
            Ok(None) => shelf.message = "No files on clipboard.".into(),
            Err(e) => shelf.message = e.to_string(),
        }
        cx.notify();
    }
    fn restore_copy(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let files = (paths, Transfer::Copy);
        let shelf = &mut self.ops.shelf;
        shelf.message = match self.ops.system.publish(&files) {
            Ok(()) => "Copied. Paste into any folder.".into(),
            Err(e) => format!("FilePika clipboard only: {e}"),
        };
        shelf.remember(&files, cx);
        self.ops.clipboard = Some(files);
        cx.notify();
    }
    pub(super) fn shelf_key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let shelf = &mut self.ops.shelf;
        if !shelf.visible {
            return false;
        }
        let k = &e.keystroke;
        if let Some(input) = &mut shelf.edit {
            match k.key.as_str() {
                "escape" => shelf.edit = None,
                "enter" if !e.is_held => {
                    let name = input.text.trim().to_owned();
                    if name.is_empty()
                        || name.chars().count() > 48
                        || name.chars().any(char::is_control)
                        || shelf.data.items.iter().enumerate().any(|(i, item)| {
                            i != shelf.data.active && item.name.eq_ignore_ascii_case(&name)
                        })
                    {
                        shelf.message = "Choose a unique name of 1–48 characters.".into();
                    } else {
                        shelf.current_mut().name = name;
                        shelf.message.clear();
                        shelf.edit = None;
                        shelf.save();
                    }
                }
                _ => input.edit(k, cx),
            }
        } else if k.key == "escape" && self.ops.running.is_none() {
            shelf.visible = false
        } else {
            return false;
        }
        cx.stop_propagation();
        cx.notify();
        true
    }
}

#[derive(Clone, Copy)]
enum Action {
    Copy,
    Move,
    Zip,
    Encrypt,
    Share,
    Clipboard,
}
impl Workspace {
    fn shelf_action(&mut self, action: Action, cx: &mut Context<Self>) {
        let paths = self.ops.shelf.current().paths.clone();
        if paths.is_empty() {
            return;
        }
        let dest = self.panes[self.active]
            .read(cx)
            .current()
            .history
            .current()
            .to_owned();
        if matches!(action, Action::Clipboard) {
            self.restore_copy(paths, cx);
            return;
        }
        if archive_source(&dest, cx).is_some()
            || self.ops.running.is_some()
                && !(self.ops.queue.active() && matches!(action, Action::Copy | Action::Move))
        {
            self.ops.shelf.message =
                "Choose a local folder and wait for the current operation.".into();
            cx.notify();
            return;
        }
        match action {
            Action::Copy | Action::Move => self.transfer(
                paths,
                dest,
                if matches!(action, Action::Copy) {
                    Transfer::Copy
                } else {
                    Transfer::Cut
                },
                false,
                cx,
            ),
            Action::Zip => self.compress_shelf(paths, cx),
            Action::Encrypt => self.encrypt_shelf(paths, cx),
            Action::Share => self.open_share(Some(paths), cx),
            Action::Clipboard => unreachable!(),
        }
        self.ops.shelf.visible = false;
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{Collection, Shelf, State, Transfer, Workspace};
    use gpui::{ExternalPaths, FileDropEvent, Modifiers, MouseButton, TestAppContext, point, px};
    use std::fs;

    #[test]
    fn save_reload_and_move() {
        let tmp = tempfile::tempdir().unwrap();
        let config = tmp.path().join("settings/shelves.json");
        let a = tmp.path().join("a");
        let b = tmp.path().join("b");
        let mut state = State {
            store: Some(config.clone()),
            ..Default::default()
        };
        state.data.items.push(Shelf {
            name: "Photos".into(),
            paths: vec![a.join("one")],
        });
        state.data.active = 1;
        state.history.push((vec![a.join("one")], Transfer::Cut));
        state.reconcile(&[(a, b.clone())].into(), &Default::default());
        let data = Collection::load(&config).unwrap();
        assert_eq!(data.active, 1);
        assert_eq!(data.items[1].paths, [b.join("one")]);
        assert_eq!(state.history[0].0, [b.join("one")]);
        state.reconcile(&Default::default(), &[b].into());
        assert!(state.history.is_empty());
        assert!(Collection::load(&config).unwrap().items[1].paths.is_empty());
    }
    #[gpui::test]
    fn drop_shelf_and_copy_here(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let src = tempfile::tempdir().unwrap();
        let a = src.path().join("one");
        let b = src.path().join("two");
        fs::write(&a, b"a").unwrap();
        fs::write(&b, b"b").unwrap();
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(tmp.path().into(), w, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("ctrl-shift-space");
        cx.run_until_parked();
        let position = cx.debug_bounds("shelf-drop").unwrap().center();
        cx.simulate_event(FileDropEvent::Entered {
            position,
            paths: ExternalPaths(vec![a.clone(), b.clone(), a.clone()].into_iter().collect()),
        });
        cx.simulate_event(FileDropEvent::Pending { position });
        cx.simulate_event(FileDropEvent::Submit { position });
        cx.run_until_parked();
        ws.read_with(cx, |s, _| {
            assert_eq!(
                s.ops.shelf.current().paths.len(),
                2,
                "position={position:?} msg={} files={:?}",
                s.ops.shelf.message,
                fs::read_dir(tmp.path()).unwrap().collect::<Vec<_>>()
            )
        });
        assert!(!tmp.path().join("one").exists());
        let pos = cx.debug_bounds("shelf-copy").unwrap().center();
        cx.simulate_click(pos, Modifiers::none());
        cx.run_until_parked();
        assert_eq!(fs::read(tmp.path().join("one")).unwrap(), b"a");
        assert_eq!(fs::read(tmp.path().join("two")).unwrap(), b"b");
        assert!(a.exists() && b.exists());
    }
    #[gpui::test]
    fn pin_window(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(tmp.path().into(), w, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("ctrl-shift-space");
        cx.run_until_parked();
        let pos = cx.debug_bounds("shelf-pin").unwrap().center();
        cx.simulate_click(pos, Modifiers::none());
        cx.run_until_parked();
        ws.read_with(cx, |s, _| {
            assert!(!s.ops.shelf.visible);
            assert!(s.ops.shelf.floating.as_ref().unwrap().upgrade().is_some());
        });
    }
    #[gpui::test]
    fn drag_history_and_named_shelf(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let a = tmp.path().join("one");
        fs::write(&a, b"abc").unwrap();
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(tmp.path().into(), w, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("down ctrl-c ctrl-x ctrl-shift-space");
        cx.run_until_parked();
        let src = cx.debug_bounds("row-0").unwrap();
        let src = point(src.left() + px(38.), src.center().y);
        let dst = cx.debug_bounds("shelf-drop").unwrap().center();
        let left = MouseButton::Left;
        cx.simulate_mouse_down(src, left, Modifiers::none());
        cx.simulate_mouse_move(point(src.x + px(15.), src.y), left, Modifiers::none());
        cx.simulate_mouse_move(dst, left, Modifiers::none());
        cx.simulate_mouse_up(dst, left, Modifiers::none());
        cx.run_until_parked();
        ws.read_with(cx, |s, _| {
            assert_eq!(s.ops.shelf.current().paths, [a.clone()]);
            assert_eq!(s.ops.shelf.history, [(vec![a.clone()], Transfer::Cut)]);
        });
        let pos = cx.debug_bounds("shelf-new").unwrap().center();
        cx.simulate_click(pos, Modifiers::none());
        cx.simulate_keystrokes("w o r k enter");
        cx.run_until_parked();
        for id in ["shelf-history", "restore", "history-clear"] {
            let pos = cx.debug_bounds(id).unwrap().center();
            cx.simulate_click(pos, Modifiers::none());
            cx.run_until_parked();
        }
        ws.read_with(cx, |s, _| {
            assert_eq!(s.ops.shelf.current().name, "work");
            assert!(s.ops.shelf.current().paths.is_empty());
            assert!(s.ops.shelf.history.is_empty());
            assert_eq!(s.ops.clipboard, Some((vec![a], Transfer::Copy)));
        });
    }
}
