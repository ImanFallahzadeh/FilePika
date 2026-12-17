pub mod operations;
pub mod search;

use std::{
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Debug)]
pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub folder: bool,
    pub size: Option<u64>,
    pub hidden: bool,
    pub modified: Option<std::time::SystemTime>,
    key: String,
}

impl Entry {
    fn from_item(item: fs::DirEntry, info: Option<fs::Metadata>) -> Self {
        let path = item.path();
        let name = item.file_name().to_string_lossy().into_owned();

        let folder = match info.as_ref() {
            Some(m) if !m.is_symlink() => m.is_dir(),
            _ => path.is_dir(),
        };
        let size = info.as_ref().filter(|m| m.is_file()).map(|m| m.len());
        let hidden = name.starts_with('.');
        #[cfg(windows)]
        let hidden = hidden
            || info.as_ref().is_some_and(|m| {
                use std::os::windows::fs::MetadataExt;
                m.file_attributes() & 2 != 0
            });
        Entry {
            modified: info.as_ref().and_then(|m| m.modified().ok()),
            path,
            key: name.to_lowercase(),
            name,
            folder,
            size,
            hidden,
        }
    }
}
#[derive(Default)]
pub struct Listing {
    pub entries: Vec<Entry>,
    pub skipped: usize,
}

impl Listing {
    pub fn read(dir: &Path) -> io::Result<Self> {
        let mut listing = Self::default();
        for result in fs::read_dir(dir)? {
            let Ok(item) = result else {
                listing.skipped += 1;
                continue;
            };
            let info = item.metadata().ok();
            listing.entries.push(Entry::from_item(item, info));
        }
        listing.entries.sort_unstable_by(|a, b| {
            b.folder
                .cmp(&a.folder)
                .then_with(|| a.key.cmp(&b.key))
                .then_with(|| a.path.cmp(&b.path))
        });
        Ok(listing)
    }

    pub fn visible(&self, filter: &str, show_hidden: bool) -> Vec<usize> {
        let key = filter.to_lowercase();
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, e)| (show_hidden || !e.hidden) && e.key.contains(&key))
            .map(|(i, _)| i)
            .collect()
    }
}

pub struct History {
    paths: Vec<PathBuf>,
    index: usize,
}
impl History {
    pub fn new(path: PathBuf) -> Self {
        Self {
            paths: vec![path],
            index: 0,
        }
    }
    pub fn current(&self) -> &Path {
        &self.paths[self.index]
    }
    pub fn visit(&mut self, path: PathBuf) {
        if self.current() == path {
            return;
        }
        self.paths.truncate(self.index + 1);
        self.paths.push(path);
        self.index += 1;
    }
    pub fn apply_moves(&mut self, moves: &std::collections::HashMap<PathBuf, PathBuf>) {
        if moves.is_empty() {
            return;
        }
        for path in &mut self.paths {
            if let Some((from, to)) = path.ancestors().find_map(|p| moves.get_key_value(p)) {
                let rest = path.strip_prefix(from).unwrap();
                *path = if rest.as_os_str().is_empty() {
                    to.to_owned()
                } else {
                    to.join(rest)
                };
            }
        }
    }
    pub fn can_step(&self, delta: isize) -> bool {
        self.index
            .checked_add_signed(delta)
            .is_some_and(|i| i < self.paths.len())
    }
    pub fn step(&mut self, delta: isize) -> bool {
        if !self.can_step(delta) {
            return false;
        }
        self.index = self.index.checked_add_signed(delta).unwrap();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn branching_history() {
        let mut h = History::new("a".into());
        assert!(!h.step(-1));
        h.visit("b".into());
        h.visit("b".into());
        assert!(h.step(-1));
        assert_eq!(h.current(), Path::new("a"));
        assert!(h.step(1));
        h.step(-1);
        h.visit("c".into());
        assert!(!h.step(1));
        assert_eq!(h.current(), Path::new("c"));
    }
    #[test]
    fn real_directory() {
        let root = std::env::temp_dir().join(format!("filepika-test-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        fs::create_dir(root.join("Zoo")).unwrap();
        fs::write(root.join("a.TXT"), "abc").unwrap();
        fs::write(root.join(".dot"), "").unwrap();
        let l = Listing::read(&root).unwrap();
        assert_eq!(l.visible("", false), [0, 2]);
        assert_eq!(l.visible("TXT", true), [2]);
        assert_eq!(l.entries[2].size, Some(3));
        assert_eq!(l.entries[0].name, "Zoo");
        assert!(Listing::read(&root.join("a.TXT")).is_err());
        fs::remove_file(root.join(".dot")).unwrap();
        fs::remove_file(root.join("a.TXT")).unwrap();
        fs::remove_dir(root.join("Zoo")).unwrap();
        fs::remove_dir(root).unwrap();
    }
}
