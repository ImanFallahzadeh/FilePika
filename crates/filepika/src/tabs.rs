use super::*;
use std::collections::BTreeSet;

pub(super) struct Tab {
    pub id: usize,
    pub group: Option<String>,
    pub history: History,
    pub listing: Listing,
    pub visible: Vec<usize>,
    pub selected: Option<usize>,
    pub marked: BTreeSet<usize>,
    anchor: Option<usize>,
    pub scroll: UniformListScrollHandle,
    pub query: String,
    pub recursive: bool,
    pub search_task: Option<Task<()>>,
    pub sort: Sort,
    pub descending: bool,
    pub hidden: bool,
    pub grid: bool,
    pub icon_zoom: usize,
    pub zoom_anchor: Option<usize>,
    pub preview: bool,
    pub columns: usize,
    pub busy: bool,
    pub error: Option<String>,
    pub generation: u64,
}
impl Tab {
    pub fn new(id: usize, path: PathBuf, cx: &App) -> Self {
        let prefs = cx.global::<Settings>();
        Self {
            id,
            group: None,
            history: History::new(path),
            listing: Listing::default(),
            visible: vec![],
            selected: None,
            marked: BTreeSet::new(),
            anchor: None,
            scroll: UniformListScrollHandle::new(),
            query: String::new(),
            recursive: false,
            search_task: None,
            sort: Sort::Name,
            descending: false,
            hidden: prefs.hidden,
            grid: prefs.grid,
            icon_zoom: 2,
            zoom_anchor: None,
            preview: prefs.preview,
            columns: 1,
            busy: false,
            error: None,
            generation: 0,
        }
    }
    pub fn reset_query(&mut self) {
        self.query.clear();
        self.recursive = false;
    }
    pub fn change_sort(&mut self, sort: Sort) {
        self.descending = sort == self.sort && !self.descending;
        self.sort = sort;
        self.resort();
    }
    pub fn resort(&mut self) {
        let marked: BTreeSet<_> = self.marked.iter().map(|&i| self.visible[i]).collect();
        let lead = self.selected.map(|i| self.visible[i]);
        let anchor = self.anchor.map(|i| self.visible[i]);
        self.sort
            .apply(&self.listing, &mut self.visible, self.descending);
        self.marked.clear();
        for (i, &id) in self.visible.iter().enumerate() {
            if marked.contains(&id) {
                self.marked.insert(i);
            }
            if Some(id) == lead {
                self.selected = Some(i);
            }
            if Some(id) == anchor {
                self.anchor = Some(i);
            }
        }
        self.scroll = UniformListScrollHandle::new();
        if let Some(i) = self.selected {
            self.scroll
                .scroll_to_item(i / self.columns.max(1), ScrollStrategy::Nearest);
        }
    }
    pub fn refilter(&mut self) {
        if !self.busy {
            self.visible = self.listing.visible(&self.query, self.hidden);
            if self.sort != Sort::Name || self.descending {
                self.sort
                    .apply(&self.listing, &mut self.visible, self.descending);
            }
        }
        self.clear_selection();
        self.scroll = UniformListScrollHandle::new();
    }
    pub fn clear_selection(&mut self) {
        self.selected = None;
        self.anchor = None;
        self.marked.clear();
    }
    pub fn select(&mut self, i: usize, toggle: bool, extend: bool) {
        if i >= self.visible.len() {
            return;
        }
        if !toggle {
            self.marked.clear();
        }
        if extend {
            let start = *self.anchor.get_or_insert(self.selected.unwrap_or(i));
            self.marked.extend(start.min(i)..=start.max(i));
        } else {
            self.anchor = Some(i);
            if !self.marked.insert(i) {
                self.marked.remove(&i);
            }
        }
        self.selected = if self.marked.contains(&i) {
            Some(i)
        } else {
            self.marked.last().copied()
        };
    }
    pub fn select_all(&mut self) {
        self.marked = (0..self.visible.len()).collect();
        self.selected = self.marked.last().copied();
        self.anchor = self.marked.first().copied();
    }
    pub fn selected_entries(&self) -> Vec<&filepika_core::Entry> {
        let mut entries: Vec<_> = self
            .marked
            .iter()
            .map(|&i| &self.listing.entries[self.visible[i]])
            .collect();
        if self.recursive && entries.len() > 1 {
            // A selected folder already covers all matching descendants in the batch.
            let selected: std::collections::HashSet<_> =
                entries.iter().map(|e| e.path.as_path()).collect();
            entries.retain(|e| !e.path.ancestors().skip(1).any(|dir| selected.contains(dir)));
        }
        entries
    }
    pub fn selected_paths(&self) -> Vec<PathBuf> {
        self.selected_entries()
            .into_iter()
            .map(|e| e.path.clone())
            .collect()
    }
}
impl Browser {
    pub fn current(&self) -> &Tab {
        &self.tabs[self.active]
    }
    pub fn current_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.active]
    }
    pub fn activate_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.tabs.len() {
            self.active = index;
            cx.notify();
        }
    }
    pub fn cycle_tab(&mut self, reverse: bool, cx: &mut Context<Self>) {
        let n = self.tabs.len();
        self.activate_tab((self.active + if reverse { n - 1 } else { 1 }) % n, cx);
    }
    pub fn new_tab(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.tabs.push(Tab::new(self.next_id, path, cx));
        self.next_id += 1;
        self.active = self.tabs.len() - 1;
        self.load(cx);
    }
    pub fn close_tab(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.tabs.len() == 1 || index >= self.tabs.len() {
            return;
        }
        let removed = self.tabs.remove(index);
        if self.closed.len() == 10 {
            self.closed.remove(0);
        }
        self.closed.push(removed.history.current().to_owned());
        if index < self.active || self.active == self.tabs.len() {
            self.active -= 1;
        }
        cx.notify();
    }
    pub fn open_folder_tab(&mut self, i: usize, cx: &mut Context<Self>) {
        let tab = self.current();
        if let Some(&idx) = tab.visible.get(i)
            && tab.listing.entries[idx].folder
        {
            self.new_tab(tab.listing.entries[idx].path.clone(), cx);
        }
    }
    // A tab can move or close before a scan or file launch returns.
    pub fn request_tab(&mut self, key: (usize, u64)) -> Option<&mut Tab> {
        self.tabs
            .iter_mut()
            .find(|tab| (tab.id, tab.generation) == key)
    }
}

#[cfg(test)]
mod tests {
    use super::Browser;
    use gpui::{Modifiers, TestAppContext, VisualTestContext};
    use std::path::PathBuf;

    fn click(cx: &mut VisualTestContext, name: &'static str, ctrl: bool) {
        let pos = cx
            .debug_bounds(name)
            .unwrap_or_else(|| panic!("missing {name}"))
            .center();
        cx.simulate_click(
            pos,
            Modifiers {
                control: ctrl,
                ..Modifiers::none()
            },
        );
        cx.run_until_parked();
    }

    #[gpui::test]
    fn tabs_keep_independent_state(cx: &mut TestAppContext) {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let (app, cx) = cx.add_window_view(|w, cx| Browser::new(root.clone(), w, cx));
        cx.simulate_keystrokes("s r c down ctrl-h down ctrl-enter");
        cx.run_until_parked();
        app.read_with(cx, |s, _| {
            assert_eq!(s.tabs.len(), 2);
            assert_eq!(s.current().history.current(), root.join("src"));
            assert!(!s.current().hidden);
            assert!(s.current().query.is_empty());
        });
        cx.simulate_keystrokes("alt-up ctrl-shift-tab");
        cx.run_until_parked();
        app.read_with(cx, |s, _| {
            assert_eq!(s.active, 0);
            assert_eq!(s.current().query, "src");
            assert!(s.current().hidden);
            assert_eq!(s.current().selected, Some(0));
            assert!(!s.current().history.can_step(-1));
        });
        cx.simulate_keystrokes("ctrl-tab alt-left ctrl-w ctrl-shift-t");
        cx.run_until_parked();
        app.read_with(cx, |s, _| {
            assert_eq!(s.tabs.len(), 2);
            assert_eq!(s.current().history.current(), root.join("src"));
            assert_ne!(s.current().id, 1);
        });
        cx.simulate_keystrokes("ctrl-1 ctrl-w ctrl-w");
        app.read_with(cx, |s, _| {
            assert_eq!(s.tabs.len(), 1);
            assert_eq!(s.active, 0);
        });
    }

    #[gpui::test]
    fn tab_buttons_and_background_close(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_owned();
        std::fs::create_dir(root.join("src")).unwrap();
        let (app, cx) = cx.add_window_view(|w, cx| Browser::new(root.clone(), w, cx));
        let pos = cx.debug_bounds("row-0").unwrap().center();
        cx.simulate_mouse_down(pos, gpui::MouseButton::Middle, Modifiers::none());
        cx.simulate_mouse_up(pos, gpui::MouseButton::Middle, Modifiers::none());
        assert_eq!(
            app.read_with(cx, |s, _| s.current().history.current().to_owned()),
            root.join("src")
        );
        click(cx, "new-tab", false);
        click(cx, "tab-1", false);
        click(cx, "close-0", false);
        app.read_with(cx, |s, _| {
            assert_eq!(s.tabs.len(), 2);
            assert_eq!(s.current().id, 1);
            assert_eq!(s.active, 0);
        });
        click(cx, "close-0", false);
        assert_eq!(app.read_with(cx, |s, _| s.current().id), 2);
    }

    #[gpui::test]
    fn narrow_tab_strip_wraps_and_keeps_active_tab_visible(cx: &mut TestAppContext) {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let (app, cx) = cx.add_window_view(|w, cx| Browser::new(root.clone(), w, cx));
        cx.simulate_resize(gpui::size(gpui::px(720.), gpui::px(460.)));
        cx.simulate_keystrokes("ctrl-t ctrl-t ctrl-t ctrl-t");
        cx.run_until_parked();
        assert!(cx.debug_bounds("tab-4").is_some());
        click(cx, "next-tab", false);
        assert_eq!(app.read_with(cx, |s, _| s.active), 0);
        assert!(cx.debug_bounds("tab-0").is_some());
        click(cx, "previous-tab", false);
        assert_eq!(app.read_with(cx, |s, _| s.active), 4);
        cx.simulate_keystrokes("ctrl-2 ctrl-9");
        assert_eq!(app.read_with(cx, |s, _| s.active), 4);
        assert!(cx.debug_bounds("tab-4").is_some());
    }

    #[gpui::test]
    fn late_results_do_not_cross_tabs(cx: &mut TestAppContext) {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let (app, cx) = cx.add_window_view(|w, cx| Browser::new(root.clone(), w, cx));
        app.update(cx, |s, cx| {
            s.new_tab(root.join("missing-dir"), cx);
            let key = (s.current().id, s.current().generation);
            s.close_tab(1, cx);
            s.new_tab(root.join("src"), cx);
            assert!(s.request_tab(key).is_none());
            let key = (s.current().id, s.current().generation);
            s.load(cx);
            assert!(s.request_tab(key).is_none());
            s.activate_tab(0, cx);
        });
        cx.run_until_parked();
        app.read_with(cx, |s, _| {
            assert_eq!(s.active, 0);
            assert!(s.tabs.iter().all(|t| !t.busy && t.error.is_none()));
            assert!(
                s.tabs[1]
                    .listing
                    .entries
                    .iter()
                    .any(|e| e.name == "main.rs")
            );
        });
    }
}
