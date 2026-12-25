use super::{allowed, walk_filtered, writer};
use crate::{operations::Control, search::is_link};
use notify::{
    Config, Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher, event::ModifyKind,
};
use rusqlite::{Connection, params};
use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, UNIX_EPOCH},
};

#[cfg(windows)]
mod usn;

#[derive(Default)]
struct Changes {
    paths: BTreeMap<PathBuf, bool>,
    overflow: bool,
}

impl Changes {
    fn push(&mut self, path: PathBuf, subtree: bool) {
        if self.paths.len() >= 8192 {
            self.overflow = true;
        }
        if !self.overflow {
            *self.paths.entry(path).or_default() |= subtree;
        }
    }
}

pub struct Monitor {
    _watcher: RecommendedWatcher,
    pending: Arc<Mutex<Changes>>,
    #[cfg(windows)]
    journals: Vec<usn::Journal>,
    file: PathBuf,
    roots: Vec<PathBuf>,
}

pub struct Live(Arc<Control>);
impl Drop for Live {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

impl Monitor {
    // Subscribe before scanning so a change in an already-scanned folder is queued.
    pub fn subscribe(file: &Path, roots: &[PathBuf]) -> Result<Self, String> {
        let pending = Arc::new(Mutex::new(Changes::default()));
        let queue = pending.clone();
        let cache = file.parent().ok_or("Invalid cache path")?.to_owned();
        // FSEvents reports physical paths even when a root was opened via /tmp or /var.
        #[cfg(target_os = "macos")]
        let aliases = roots
            .iter()
            .filter_map(|root| Some((root.canonicalize().ok()?, root.clone())))
            .collect::<Vec<_>>();
        let mut watcher = RecommendedWatcher::new(
            move |event: notify::Result<Event>| {
                let mut batch = queue.lock().unwrap();
                let Ok(event) = event else {
                    batch.overflow = true;
                    return;
                };
                if event.need_rescan() {
                    batch.overflow = true;
                    return;
                }
                if event.kind.is_access() {
                    return;
                }
                let subtree = !matches!(
                    event.kind,
                    EventKind::Modify(
                        ModifyKind::Data(_) | ModifyKind::Metadata(_) | ModifyKind::Any
                    )
                );
                for path in event.paths {
                    #[cfg(target_os = "macos")]
                    let path = aliases
                        .iter()
                        .find_map(|(physical, root)| {
                            path.strip_prefix(physical)
                                .ok()
                                .map(|suffix| root.join(suffix))
                        })
                        .unwrap_or(path);
                    if !path.starts_with(&cache) {
                        batch.push(path, subtree);
                    }
                }
            },
            Config::default().with_follow_symlinks(false),
        )
        .map_err(|e| e.to_string())?;
        for root in roots {
            #[cfg(target_os = "linux")]
            if root == Path::new("/") {
                watcher
                    .watch(root, RecursiveMode::NonRecursive)
                    .map_err(|e| e.to_string())?;
                for item in fs::read_dir(root).map_err(|e| e.to_string())?.flatten() {
                    let path = item.path();
                    if allowed(&path, file, roots)
                        && !item.file_name().to_string_lossy().starts_with('.')
                        && item.file_type().is_ok_and(|kind| kind.is_dir())
                        && fs::read_dir(&path).is_ok()
                    {
                        watcher
                            .watch(&path, RecursiveMode::Recursive)
                            .map_err(|e| e.to_string())?;
                    }
                }
                continue;
            }
            watcher
                .watch(root, RecursiveMode::Recursive)
                .map_err(|e| e.to_string())?;
        }
        Ok(Self {
            _watcher: watcher,
            pending,
            file: file.to_owned(),
            roots: roots.to_vec(),
            #[cfg(windows)]
            journals: roots
                .iter()
                .filter_map(|root| usn::Journal::open(root).ok())
                .collect(),
        })
    }

    pub fn start(
        mut self,
        mut signal: impl FnMut(Result<&'static str, String>) + Send + 'static,
    ) -> Result<Live, String> {
        let stop = Arc::new(Control::default());
        let control = stop.clone();
        thread::Builder::new()
            .name("filepika-index".into())
            .spawn(move || {
                let result = self.run(&control, &mut signal);
                if let Err(error) = result
                    && !control.cancelled()
                {
                    signal(Err(error));
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Live(stop))
    }

    fn backend(&self) -> &'static str {
        #[cfg(windows)]
        if !self.journals.is_empty() {
            return "USN Journal + Windows events";
        }
        #[cfg(windows)]
        return "Windows directory events";
        #[cfg(target_os = "linux")]
        return "inotify";
        #[cfg(target_os = "macos")]
        return "FSEvents";
    }

    fn run(
        &mut self,
        stop: &Control,
        signal: &mut impl FnMut(Result<&'static str, String>),
    ) -> Result<(), String> {
        let mut db = writer(&self.file)?;
        #[cfg(windows)]
        self.journals.retain_mut(|journal| {
            journal
                .poll(&mut self.pending.lock().unwrap(), &self.file)
                .is_ok()
        });
        signal(Ok(self.backend()));
        while !stop.cancelled() {
            thread::sleep(Duration::from_millis(350));
            if stop.cancelled() {
                break;
            }
            let batch = std::mem::take(&mut *self.pending.lock().unwrap());
            #[cfg(windows)]
            let batch = {
                let mut batch = batch;
                let before = self.backend();
                self.journals
                    .retain_mut(|journal| journal.poll(&mut batch, &self.file).is_ok());
                if self.backend() != before {
                    signal(Ok(self.backend()));
                }
                batch
            };
            if batch.overflow {
                return Err("Watcher overflow. Press F5 to resync.".into());
            }
            if batch.paths.is_empty() {
                continue;
            }
            if apply(&mut db, &self.file, &self.roots, batch, stop).map_err(|e| e.to_string())? {
                signal(Ok(self.backend()));
            }
        }
        Ok(())
    }
}

fn visible(
    path: &Path,
    root: &Path,
    file: &Path,
    roots: &[PathBuf],
) -> io::Result<Option<fs::Metadata>> {
    let mut current = root.to_owned();
    for part in path.strip_prefix(root).unwrap().components() {
        let std::path::Component::Normal(name) = part else {
            return Ok(None);
        };
        current.push(name);
        if name.to_string_lossy().starts_with('.') || !allowed(&current, file, roots) {
            return Ok(None);
        }
        let meta = match fs::symlink_metadata(&current) {
            Ok(m) => m,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        if is_link(&meta) || !(meta.is_file() || meta.is_dir()) {
            return Ok(None);
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if meta.file_attributes() & 2 != 0 {
                return Ok(None);
            }
        }
        if current == path {
            return Ok(Some(meta));
        }
    }
    Ok(None)
}

fn insert(
    db: &Connection,
    path: &Path,
    folder: bool,
    size: Option<u64>,
    modified: Option<std::time::SystemTime>,
) -> rusqlite::Result<usize> {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return Ok(0);
    };
    let Some(path) = path.to_str() else {
        return Ok(0);
    };
    let date = modified
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs());
    db.prepare_cached("INSERT INTO files VALUES(?,?,?,?,?)")?
        .execute(params![name.to_lowercase(), path, folder, size, date])?;
    db.prepare_cached("INSERT INTO paths VALUES(?,?)")?
        .execute(params![path, db.last_insert_rowid()])
}

// Delete descendants using an indexed half-open range. Siblings such as "src2"
// and names containing SQL wildcard characters are never matched by accident.
fn apply(
    db: &mut Connection,
    file: &Path,
    roots: &[PathBuf],
    batch: Changes,
    stop: &Control,
) -> Result<bool, Box<dyn std::error::Error>> {
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let scope: Option<String> = tx.query_row("SELECT max(scope) FROM info", [], |r| r.get(0))?;
    if scope != Some(serde_json::to_string(roots)?) {
        return Err("Index scope changed. Reopen Instant Search.".into());
    }
    let mut delta = 0i64;
    let mut changed = false;
    for (path, subtree) in batch.paths {
        if stop.cancelled() {
            return Ok(false);
        }
        let Some(root) = roots
            .iter()
            .filter(|r| path.starts_with(r))
            .max_by_key(|r| r.components().count())
        else {
            continue;
        };
        if path == *root {
            if !root.is_dir() {
                return Err("Indexed location unavailable. Press F5 to reconnect.".into());
            }
            continue;
        }
        let Some(key) = path.to_str() else { continue };
        let meta = match visible(&path, root, file, roots) {
            Ok(m) => m,
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => None,
            Err(e) => return Err(e.into()),
        };
        let directory = meta.as_ref().is_some_and(fs::Metadata::is_dir);
        let subtree = subtree
            || (directory
                && !tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM paths WHERE path=?)",
                    [key],
                    |r| r.get::<_, bool>(0),
                )?);
        let sep = std::path::MAIN_SEPARATOR;
        let low = format!("{key}{sep}");
        let high = if directory && !subtree {
            low.clone()
        } else {
            format!("{key}{}", char::from(sep as u8 + 1))
        };
        tx.prepare_cached("DELETE FROM files WHERE rowid IN (SELECT id FROM paths WHERE path=?1 OR (path>=?2 AND path<?3))")?.execute(params![key,low,high])?;
        let removed = tx
            .prepare_cached("DELETE FROM paths WHERE path=?1 OR (path>=?2 AND path<?3)")?
            .execute(params![key, low, high])?;
        changed |= removed > 0;
        delta -= removed as i64;
        let Some(meta) = meta else { continue };
        delta += insert(
            &tx,
            &path,
            directory,
            meta.is_file().then_some(meta.len()),
            meta.modified().ok(),
        )? as i64;
        changed = true;
        if directory && subtree {
            let mut error = None;
            walk_filtered(
                &path,
                false,
                || stop.cancelled(),
                |p| allowed(p, file, roots),
                |entry| {
                    match insert(&tx, &entry.path, entry.folder, entry.size, entry.modified) {
                        Ok(n) => delta += n as i64,
                        Err(e) => {
                            error = Some(e);
                            return false;
                        }
                    }
                    true
                },
            );
            if let Some(e) = error {
                return Err(e.into());
            }
        }
    }
    if stop.cancelled() {
        return Ok(false);
    }
    tx.execute("UPDATE info SET indexed=indexed+?", [delta])?;
    tx.commit()?;
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::instant::{find, rebuild};
    use std::sync::mpsc;

    #[test]
    fn native_events_update_live_index() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("files");
        let file = tmp.path().join("cache/index.sqlite");
        let roots = vec![root.clone()];
        fs::create_dir(&root).unwrap();
        fs::write(root.join("src2"), "keep").unwrap();
        #[cfg(windows)]
        match usn::Journal::open(&root) {
            Err(e) => eprintln!("USN unavailable: {e}"),
            Ok(mut journal) => {
                fs::write(root.join("src2"), "keep").unwrap();
                let mut batch = Changes::default();
                match journal.poll(&mut batch, &file) {
                    Ok(()) => eprintln!(
                        "USN read succeeded, test path observed: {}",
                        batch.paths.contains_key(&root.join("src2"))
                    ),
                    Err(e) => eprintln!("USN read unavailable: {e}"),
                }
            }
        }
        let monitor = Monitor::subscribe(&file, &roots).unwrap();
        rebuild(&file, &roots, &Control::default(), |_| {}).unwrap();
        let (tx, rx) = mpsc::channel();
        let _live = monitor
            .start(move |msg| {
                let _ = tx.send(msg);
            })
            .unwrap();
        let next = || rx.recv_timeout(Duration::from_secs(10)).unwrap().unwrap();
        eprintln!("Backend: {}", next());
        let wait = |query: &str, hits: usize, total: usize| {
            for _ in 0..10 {
                next();
                let result = find(&file, query, Arc::default()).unwrap();
                if result.hits.len() == hits && result.indexed == total {
                    return;
                }
            }
            panic!("Did not converge for {query}");
        };
        let src = root.join("src");
        fs::create_dir(&src).unwrap();
        fs::write(src.join("test.txt"), "abc").unwrap();
        wait("test size:3", 1, 3);
        fs::write(src.join("test.txt"), "longer").unwrap();
        wait("test size:6", 1, 3);
        fs::rename(&src, root.join("renamed")).unwrap();
        wait("test path:renamed", 1, 3);
        fs::remove_dir_all(root.join("renamed")).unwrap();
        wait("src2", 1, 1);
        assert!(find(&file, "test", Arc::default()).unwrap().hits.is_empty());
    }
}
