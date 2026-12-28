use super::*;
use std::ffi::OsString;

#[derive(Clone)]
pub struct Item {
    pub entry: trash::TrashItem,
    #[cfg(target_os = "macos")]
    identity: (u64, u64, i64),
}
impl Item {
    pub fn known_date(&self) -> bool {
        // Untracked Finder items only have an approximate change time.
        self.entry.time_deleted > 0
            && (!cfg!(target_os = "macos") || self.entry.original_parent.is_absolute())
    }
    pub fn label(&self) -> String {
        self.entry.original_path().display().to_string()
    }
    pub fn time(&self) -> String {
        if self.entry.time_deleted <= 0 {
            "Unknown".into()
        } else {
            date(self.entry.time_deleted as u64)
        }
    }
    pub fn expired(&self, days: u64) -> bool {
        self.known_date() && now().saturating_sub(self.entry.time_deleted as u64) >= days * 86400
    }
    fn matches(&self, other: &Self) -> bool {
        #[cfg(target_os = "macos")]
        if self.identity != other.identity {
            return false;
        }
        self.entry.id == other.entry.id
            && self.entry.original_path() == other.entry.original_path()
            && self.entry.time_deleted == other.entry.time_deleted
    }
    pub fn restore(&self, destination: Option<PathBuf>) -> io::Result<PathBuf> {
        let current = list()?
            .into_iter()
            .find(|t| t.matches(self))
            .ok_or_else(|| err("Trash changed. Refresh first."))?;
        let mut item = current.entry;
        if let Some(folder) = destination {
            item.original_parent = folder;
        }
        if !item.original_parent.is_absolute()
            || item
                .original_parent
                .components()
                .any(|c| c == std::path::Component::ParentDir)
            || Path::new(&item.name).file_name() != Some(item.name.as_os_str())
        {
            return Err(err("Choose a valid restore folder."));
        }
        directory(&item.original_parent)?;
        let target = item.original_path();
        match fs::symlink_metadata(&target) {
            Ok(_) => return Err(err("Name already in use. Choose a different folder.")),
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e),
        }
        #[cfg(not(target_os = "macos"))]
        trash::os_limited::restore_all([item]).map_err(io::Error::other)?;
        #[cfg(target_os = "macos")]
        {
            rename_exclusive(Path::new(&item.id), &target)?;
            forget(self.identity);
        }
        Ok(target)
    }
    pub fn preview(&self) -> io::Result<String> {
        #[cfg(not(target_os = "macos"))]
        let size = trash::os_limited::metadata(&self.entry)
            .map_err(io::Error::other)?
            .size;
        #[cfg(target_os = "macos")]
        let size = {
            let m = fs::symlink_metadata(Path::new(&self.entry.id))?;
            if m.is_symlink() {
                return Err(err("Link preview unavailable."));
            }
            if m.is_dir() {
                trash::TrashItemSize::Entries(fs::read_dir(Path::new(&self.entry.id))?.count())
            } else {
                trash::TrashItemSize::Bytes(m.len())
            }
        };
        match size {
            trash::TrashItemSize::Entries(n) => Ok(format!("Folder · {n} entries")),
            trash::TrashItemSize::Bytes(bytes) => {
                let mut summary = format!("File · {}", crate::view::bytes(bytes));
                if let Some(path) = payload(&self.entry.id)
                    && let Ok(text) = snippet(&path)
                {
                    summary.push('\n');
                    summary.push_str(&text);
                }
                Ok(summary)
            }
        }
    }
}
pub fn snippet(path: &Path) -> io::Result<String> {
    regular(path)?;
    let mut data = vec![];
    fs::File::open(path)?.take(4096).read_to_end(&mut data)?;
    if data.contains(&0) {
        return Ok("Binary file".into());
    }
    Ok(String::from_utf8_lossy(&data).chars().take(1500).collect())
}
#[cfg(target_os = "linux")]
fn payload(id: &OsString) -> Option<PathBuf> {
    let info = Path::new(id);
    Some(
        info.parent()?
            .parent()?
            .join("files")
            .join(info.file_stem()?),
    )
}
#[cfg(target_os = "macos")]
fn payload(id: &OsString) -> Option<PathBuf> {
    Some(PathBuf::from(id))
}
#[cfg(windows)]
fn payload(id: &OsString) -> Option<PathBuf> {
    use windows::{
        Win32::{
            System::Com::CoTaskMemFree,
            UI::Shell::{IShellItem, SHCreateItemFromParsingName, SIGDN_FILESYSPATH},
        },
        core::HSTRING,
    };
    // Called on the same COM thread as the metadata query above.
    unsafe {
        let item: IShellItem =
            SHCreateItemFromParsingName(&HSTRING::from(id.as_os_str()), None).ok()?;
        let name = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let result = name.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(name.0.cast()));
        result
    }
}
pub fn list() -> io::Result<Vec<Item>> {
    #[cfg(not(target_os = "macos"))]
    let mut items = trash::os_limited::list()
        .map_err(io::Error::other)?
        .into_iter()
        .map(|entry| Item { entry })
        .collect::<Vec<_>>();
    #[cfg(target_os = "macos")]
    let mut items = mac_list()?;
    items.sort_by_key(|i| std::cmp::Reverse(i.entry.time_deleted));
    Ok(items)
}
pub fn purge(requested: &[Item]) -> io::Result<()> {
    let current: HashMap<_, _> = list()?
        .into_iter()
        .map(|item| (item.entry.id.clone(), item))
        .collect();
    if requested.is_empty()
        || !requested.iter().all(|item| {
            current
                .get(&item.entry.id)
                .is_some_and(|now| item.matches(now))
        })
    {
        return Err(err("Trash changed. Review the list again."));
    }
    #[cfg(not(target_os = "macos"))]
    trash::os_limited::purge_all(requested.iter().map(|i| &i.entry)).map_err(io::Error::other)?;
    #[cfg(target_os = "macos")]
    for item in requested {
        let path = Path::new(&item.entry.id);
        if fs::symlink_metadata(path)?.is_dir() {
            fs::remove_dir_all(path)?
        } else {
            fs::remove_file(path)?
        }
        forget(item.identity);
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn mac_list() -> io::Result<Vec<Item>> {
    let root = dirs::home_dir()
        .ok_or_else(|| err("Missing home folder."))?
        .join(".Trash");
    mac_list_in(&root)
}
#[cfg(target_os = "macos")]
fn mac_list_in(root: &Path) -> io::Result<Vec<Item>> {
    use std::os::unix::fs::MetadataExt;
    directory(root)?;
    let mut items = vec![];
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        if entry.file_name() == ".DS_Store" {
            continue;
        }
        let m = fs::symlink_metadata(entry.path())?;
        let identity = (m.dev(), m.ino(), m.ctime());
        let original = mac_record(identity)
            .ok()
            .and_then(|p| fs::read(p).ok())
            .and_then(|data| serde_json::from_slice::<PathBuf>(&data).ok());
        let name = original
            .as_ref()
            .and_then(|p| p.file_name())
            .map(OsString::from)
            .unwrap_or_else(|| entry.file_name());
        let parent = original
            .and_then(|p| p.parent().map(Path::to_owned))
            .unwrap_or_default();
        items.push(Item {
            identity,
            entry: trash::TrashItem {
                id: entry.path().into_os_string(),
                name,
                original_parent: parent,
                time_deleted: if identity.2 > 0 { identity.2 } else { -1 },
            },
        });
    }
    Ok(items)
}

#[cfg(target_os = "macos")]
fn forget(identity: (u64, u64, i64)) {
    if let Ok(record) = mac_record(identity) {
        let _ = fs::remove_file(record);
    }
}
#[cfg(target_os = "macos")]
fn mac_record((dev, ino, changed): (u64, u64, i64)) -> io::Result<PathBuf> {
    Ok(Home::new()?
        .root
        .join("origins")
        .join(format!("{dev}-{ino}-{changed}.json")))
}
#[cfg(target_os = "macos")]
pub fn remember(path: &Path, before: &fs::Metadata) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    if let Some(item) = mac_list()?
        .into_iter()
        .find(|t| t.identity.0 == before.dev() && t.identity.1 == before.ino())
    {
        let record = mac_record(item.identity)?;
        mkdir(record.parent().unwrap())?;
        serde_json::to_writer(fs::File::create_new(record)?, path)?;
    }
    Ok(())
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn home_trash_fixture() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("note.txt"), "hello").unwrap();
    fs::write(dir.path().join(".DS_Store"), "ignored").unwrap();
    let items = mac_list_in(dir.path()).unwrap();
    assert_eq!(items.len(), 1);
    assert!(!items[0].known_date());
    assert!(items[0].preview().unwrap().contains("hello"));
}
