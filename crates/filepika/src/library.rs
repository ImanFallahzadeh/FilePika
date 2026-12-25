use super::*;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::Path,
};

pub(super) const MAX_RECENT: usize = 20;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Section {
    Favorites,
    Bookmarks,
    Recent,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(super) struct Saved {
    #[serde(with = "native_path")]
    pub path: PathBuf,
    pub folder: bool,
    pub query: String,
    pub recursive: bool,
    pub hidden: bool,
}
// Keep normal paths human-readable without losing non-Unicode file names.
mod native_path {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use std::{
        ffi::OsString,
        path::{Path, PathBuf},
    };
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Stored {
        Text(String),
        Native(OsString),
    }
    pub fn serialize<S: Serializer>(path: &Path, out: S) -> Result<S::Ok, S::Error> {
        match path.to_str() {
            Some(text) => out.serialize_str(text),
            None => path.as_os_str().serialize(out),
        }
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(input: D) -> Result<PathBuf, D::Error> {
        Ok(match Stored::deserialize(input)? {
            Stored::Text(path) => path.into(),
            Stored::Native(path) => path.into(),
        })
    }
}

impl Saved {
    pub fn item(path: PathBuf, folder: bool) -> Self {
        Self {
            path,
            folder,
            query: String::new(),
            recursive: false,
            hidden: false,
        }
    }
    pub fn bookmark(tab: &Tab) -> Self {
        Self {
            path: tab.history.current().to_owned(),
            folder: true,
            query: tab.query.clone(),
            recursive: tab.recursive,
            hidden: tab.hidden,
        }
    }
    pub fn name(&self) -> String {
        let name = self
            .path
            .file_name()
            .unwrap_or(self.path.as_os_str())
            .to_string_lossy();
        if self.query.is_empty() {
            name.into_owned()
        } else {
            format!("{} · {name}", self.query)
        }
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Library {
    pub rules: Vec<filepika_core::operations::automation::Rule>,
    pub activity: Vec<Activity>,
    pub tags: Vec<Tag>,
    pub smart: Vec<(String, String)>,
    favorites: Vec<Saved>,
    bookmarks: Vec<Saved>,
    recent: Vec<Saved>,
    #[serde(skip)]
    file: Option<PathBuf>,
    #[serde(skip)]
    pub warning: Option<String>,
    #[serde(skip)]
    pub collapsed: [bool; 3],
    #[serde(skip)]
    pub show_all_recent: bool,
}
impl Global for Library {}

#[derive(Serialize, Deserialize)]
pub(super) struct Activity {
    pub time: String,
    pub action: String,
    pub detail: String,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Tag {
    pub name: String,
    pub color: u32,
    #[serde(with = "tag_paths")]
    pub paths: HashSet<PathBuf>,
}

mod tag_paths {
    use super::*;
    #[derive(Serialize)]
    struct Ref<'a>(#[serde(with = "native_path")] &'a Path);
    #[derive(Deserialize)]
    struct Owned(#[serde(with = "native_path")] PathBuf);
    pub fn serialize<S: serde::Serializer>(
        paths: &HashSet<PathBuf>,
        s: S,
    ) -> Result<S::Ok, S::Error> {
        s.collect_seq(paths.iter().map(|path| Ref(path)))
    }
    pub fn deserialize<'de, D: serde::Deserializer<'de>>(
        d: D,
    ) -> Result<HashSet<PathBuf>, D::Error> {
        Ok(Vec::<Owned>::deserialize(d)?
            .into_iter()
            .map(|p| p.0)
            .collect())
    }
}

impl Library {
    pub fn load() -> Self {
        if cfg!(test) {
            return Self::default();
        }
        let Some(base) = dirs::data_local_dir() else {
            return Self {
                warning: Some("No local data folder. Changes are temporary.".into()),
                ..Default::default()
            };
        };
        Self::read(base.join("FilePika").join("library.json"))
    }
    fn read(file: PathBuf) -> Self {
        let data = match fs::read(&file) {
            Ok(bytes) => serde_json::from_slice::<Self>(&bytes).map_err(io::Error::other),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        };
        match data {
            Ok(mut lib) => {
                lib.file = Some(file);
                lib.recent.truncate(MAX_RECENT);
                lib
            }
            Err(e) => Self {
                warning: Some(format!("Cannot load library. Changes are temporary. {e}")),
                ..Self::default()
            },
        }
    }
    pub fn save(&mut self) {
        let Some(file) = &self.file else { return };
        let result = (|| -> io::Result<()> {
            let dir = file.parent().unwrap();
            fs::create_dir_all(dir)?;
            let mut staged = tempfile::NamedTempFile::new_in(dir)?;
            serde_json::to_writer(&mut staged, &self)?;
            staged.persist(file).map_err(|e| e.error)?;
            Ok(())
        })();
        self.warning = result.err().map(|e| format!("Library not saved. {e}"));
    }
    pub fn items(&self, section: Section) -> &[Saved] {
        match section {
            Section::Favorites => &self.favorites,
            Section::Bookmarks => &self.bookmarks,
            Section::Recent => &self.recent,
        }
    }
    pub fn remove(&mut self, section: Section, entry: &Saved) {
        let list = match section {
            Section::Favorites => &mut self.favorites,
            Section::Bookmarks => &mut self.bookmarks,
            Section::Recent => &mut self.recent,
        };
        list.retain(|e| e != entry);
        self.save();
    }
    pub fn clear_recent(&mut self) {
        self.recent.clear();
        self.show_all_recent = false;
        self.save();
    }
    pub fn record(path: PathBuf, cx: &mut App) {
        if cx.try_global::<Settings>().is_some_and(|s| s.private) {
            return;
        }
        let lib = cx.global_mut::<Self>();
        lib.recent.retain(|e| e.path != path);
        lib.recent.insert(0, Saved::item(path, false));
        lib.recent.truncate(MAX_RECENT);
        lib.save();
    }
    pub fn toggle_bookmark(&mut self, item: Saved) {
        self.collapsed[Section::Bookmarks as usize] = false;
        if self.bookmarks.contains(&item) {
            self.remove(Section::Bookmarks, &item);
        } else {
            self.bookmarks.insert(0, item);
            self.save();
        }
    }
    pub fn favorite_action(&self, tab: &Tab) -> &'static str {
        if self.all_favorites(&tab.favorite_targets()) {
            "Remove from favorites"
        } else {
            "Add to favorites"
        }
    }
    fn all_favorites(&self, targets: &[Saved]) -> bool {
        let existing: HashSet<_> = self.favorites.iter().collect();
        targets.iter().all(|item| existing.contains(item))
    }
    fn toggle_favorites(&mut self, targets: Vec<Saved>) {
        self.collapsed[Section::Favorites as usize] = false;
        let remove = self.all_favorites(&targets);
        let selected: HashSet<_> = targets.iter().collect();
        self.favorites.retain(|e| !selected.contains(e));
        if !remove {
            self.favorites.splice(0..0, targets);
        }
        self.save();
    }
    // Track only committed moves and removals, including ancestors of saved paths.
    pub fn reconcile(&mut self, moves: &HashMap<PathBuf, PathBuf>, removed: &HashSet<PathBuf>) {
        let mut changed = false;
        for list in [&mut self.favorites, &mut self.bookmarks, &mut self.recent] {
            let mut seen = HashSet::new();
            let previous = list.len();
            list.retain_mut(|item| {
                if item.path.ancestors().any(|p| removed.contains(p)) {
                    return false;
                }
                if let Some((old, new)) = item.path.ancestors().find_map(|p| moves.get_key_value(p))
                {
                    let rest = item.path.strip_prefix(old).unwrap();
                    item.path = if rest == Path::new("") {
                        new.clone()
                    } else {
                        new.join(rest)
                    };
                    changed = true;
                }
                seen.insert(item.clone())
            });
            changed |= list.len() != previous;
        }
        if !moves.is_empty() || !removed.is_empty() {
            for tag in &mut self.tags {
                tag.paths = tag
                    .paths
                    .drain()
                    .filter_map(|path| {
                        if path.ancestors().any(|p| removed.contains(p)) {
                            changed = true;
                            return None;
                        }
                        if let Some((old, new)) =
                            path.ancestors().find_map(|p| moves.get_key_value(p))
                        {
                            changed = true;
                            let suffix = path.strip_prefix(old).unwrap();
                            return Some(if suffix.as_os_str().is_empty() {
                                new.clone()
                            } else {
                                new.join(suffix)
                            });
                        }
                        Some(path)
                    })
                    .collect();
            }
            self.tags.retain(|tag| !tag.paths.is_empty());
        }
        if changed {
            self.save();
        }
    }
}
impl Tab {
    fn favorite_targets(&self) -> Vec<Saved> {
        if self.marked.is_empty() {
            return vec![Saved::item(self.history.current().to_owned(), true)];
        }
        self.marked
            .iter()
            .map(|&i| {
                let item = &self.listing.entries[self.visible[i]];
                Saved::item(item.path.clone(), item.folder)
            })
            .collect()
    }
}
impl Browser {
    pub fn toggle_favorites(&self, cx: &mut Context<Self>) {
        if archive_source(self.current().history.current(), cx).is_some() {
            return;
        }
        cx.global_mut::<Library>()
            .toggle_favorites(self.current().favorite_targets());
    }
    pub fn toggle_bookmark(&self, cx: &mut Context<Self>) {
        if archive_source(self.current().history.current(), cx).is_some() {
            return;
        }
        cx.global_mut::<Library>()
            .toggle_bookmark(Saved::bookmark(self.current()));
    }
    pub fn open_saved(
        &mut self,
        section: Section,
        item: &Saved,
        new_tab: bool,
        cx: &mut Context<Self>,
    ) {
        if !item.folder {
            self.launch_file(item.path.clone(), cx);
            return;
        }
        if new_tab {
            self.tabs
                .push(Tab::new(self.next_id, item.path.clone(), cx));
            self.next_id += 1;
            self.active = self.tabs.len() - 1;
        }
        let tab = self.current_mut();
        tab.history.visit(item.path.clone());
        tab.reset_query();
        if section == Section::Bookmarks {
            tab.query.clone_from(&item.query);
            tab.recursive = item.recursive;
            tab.hidden = item.hidden;
        }
        self.load(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{Library, Saved};

    use std::{
        collections::{HashMap, HashSet},
        fs,
    };

    #[test]
    fn rules_and_activity_round_trip() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("library.json");
        let mut lib = Library::read(file.clone());
        let rule = filepika_core::operations::automation::Rule::new(
            tmp.path().into(),
            tmp.path().join("docs"),
            "pdf,txt",
            true,
        )
        .unwrap();
        lib.rules.push(rule.clone());
        lib.activity.push(super::Activity {
            time: "2026-01-01 12:00:00".into(),
            action: "Copy".into(),
            detail: "example".into(),
        });
        lib.save();
        let restored = Library::read(file);
        assert_eq!(restored.rules, vec![rule]);
        assert_eq!(restored.activity[0].detail, "example");
    }

    #[test]
    fn persistence_tracks_moved_folders_and_removed_items() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("settings/library.json");
        let old = tmp.path().join("old");
        let new = tmp.path().join("new");
        let mut lib = Library::read(file.clone());
        lib.toggle_favorites(vec![Saved::item(old.join("a"), false)]);
        let mut bookmark = Saved::item(old.clone(), true);
        bookmark.query = "ext:txt".into();
        bookmark.recursive = true;
        lib.toggle_bookmark(bookmark);
        lib.recent.push(Saved::item(old.join("a"), false));
        lib.tags.push(super::Tag {
            name: "work".into(),
            color: 0x4599f5,
            paths: [old.join("a")].into(),
        });
        lib.smart
            .push(("Reports".into(), "tag:work ext:pdf".into()));
        lib.reconcile(&HashMap::from([(old, new.clone())]), &HashSet::new());
        let mut lib = Library::read(file.clone());
        assert_eq!(lib.tags[0].paths, HashSet::from([new.join("a")]));
        assert_eq!(lib.tags[0].color, 0x4599f5);
        assert_eq!(lib.smart[0].1, "tag:work ext:pdf");
        assert_eq!(lib.favorites[0].path, new.join("a"));
        assert_eq!(lib.recent, lib.favorites);
        assert_eq!(lib.bookmarks[0].path, new);
        assert!(lib.bookmarks[0].recursive);
        assert_eq!(lib.bookmarks[0].query, "ext:txt");
        lib.reconcile(&HashMap::new(), &HashSet::from([new]));
        let lib = Library::read(file);
        assert!(lib.tags.is_empty());
        assert_eq!(lib.smart.len(), 1);
        for list in [lib.favorites, lib.bookmarks, lib.recent] {
            assert!(list.is_empty());
        }
    }

    #[test]
    fn non_unicode_bookmark_round_trips() {
        #[cfg(windows)]
        let name = {
            use std::os::windows::ffi::OsStringExt;
            std::ffi::OsString::from_wide(&[0xd800])
        };
        #[cfg(unix)]
        let name = {
            use std::os::unix::ffi::OsStringExt;
            std::ffi::OsString::from_vec(vec![0xff])
        };
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("library.json");
        let mut lib = Library::read(file.clone());
        let item = Saved::item(tmp.path().join(name), true);
        lib.toggle_bookmark(item.clone());
        assert_eq!(Library::read(file).bookmarks, vec![item]);
    }

    #[test]
    fn corrupt_library_is_not_overwritten() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("library.json");
        fs::write(&file, "bad data").unwrap();
        let mut lib = Library::read(file.clone());
        assert!(lib.warning.is_some());
        lib.toggle_bookmark(Saved::item(tmp.path().to_owned(), true));
        assert_eq!(fs::read_to_string(file).unwrap(), "bad data");
    }
}
