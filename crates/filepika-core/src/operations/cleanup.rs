//! Smart Cleanup only moves reviewed candidates to system Trash.
use super::{Control, Identity, identity, invalid, metadata};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::Arc,
    time::SystemTime,
};

const DAY: u64 = 86400;
const LIMIT: usize = 50_000;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Folder,
    Downloads,
    Temp,
    Cache,
    AppData,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Temporary,
    Cache,
    StaleCache,
    Empty,
    Download,
    Large,
}
impl Kind {
    pub const ALL: [Self; 6] = [
        Self::Temporary,
        Self::Cache,
        Self::StaleCache,
        Self::Empty,
        Self::Download,
        Self::Large,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Temporary => "Temporary",
            Self::Cache => "App cache",
            Self::StaleCache => "Stale cache",
            Self::Empty => "Empty folder",
            Self::Download => "Old download",
            Self::Large => "Large file",
        }
    }
}
#[derive(Debug)]
struct Root {
    path: PathBuf,
    canonical: PathBuf,
}
#[derive(Clone, Debug)]
pub struct Candidate {
    root: Arc<Root>,
    path: PathBuf,
    guard: Identity,
    modified: SystemTime,
    pub kind: Kind,
    pub bytes: u64,
    pub days: u64,
}
impl Candidate {
    pub fn path(&self) -> &Path {
        &self.path
    }
}
#[derive(Default)]
pub struct Report {
    pub items: Vec<Candidate>,
    pub skipped: usize,
    pub limited: bool,
}
fn protected(name: &str) -> bool {
    name.starts_with('.')
        || name.starts_with('$')
        || matches!(
            name,
            "filepika backups"
                | "filepika"
                | "system volume information"
                | "windows"
                | "program files"
                | "program files (x86)"
                | "programdata"
                | "appdata"
                | "library"
                | "applications"
                | "system"
                | "node_modules"
                | "lost+found"
                | "trash"
                | "recycler"
                | "recovery"
                | "winsxs"
        )
}
fn eligible(m: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Hidden, system, offline, reparse and recall-on-access entries.
        if m.file_attributes() & (2 | 4 | 0x1000 | 0x400 | 0x40000 | 0x400000) != 0 {
            return false;
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: geteuid has no preconditions.
        if m.uid() != unsafe { libc::geteuid() } || (m.is_file() && m.nlink() > 1) {
            return false;
        }
    }
    !m.permissions().readonly()
}
fn cache_dir(name: &str) -> bool {
    matches!(
        name,
        "cache"
            | "caches"
            | "code cache"
            | "gpucache"
            | "cache2"
            | "shadercache"
            | "dawncache"
            | "thumbnails"
            | "httpcache"
            | "cache_data"
    )
}
fn classify(scope: Scope, name: &str, days: u64, bytes: u64, in_cache: bool) -> Option<Kind> {
    if matches!(scope, Scope::Cache | Scope::AppData) {
        return match (in_cache, days) {
            (true, 180..) => Some(Kind::StaleCache),
            (true, 30..) => Some(Kind::Cache),
            _ => None,
        };
    }
    if scope == Scope::Temp {
        return (days >= 7).then_some(Kind::Temporary);
    }
    if days >= 7
        && [".tmp", ".temp", ".crdownload", ".part", ".partial"]
            .iter()
            .any(|s| name.ends_with(s))
    {
        Some(Kind::Temporary)
    } else if scope == Scope::Downloads && days >= 30 {
        Some(Kind::Download)
    } else if days >= 90 && bytes >= 100 * 1024 * 1024 {
        Some(Kind::Large)
    } else {
        None
    }
}

pub fn scan(path: &Path, scope: Scope, c: &Control) -> io::Result<Report> {
    c.check()?;
    let meta = metadata(path)?;
    if !path.is_absolute()
        || !meta.is_dir()
        || path.parent().is_none()
        || path
            .components()
            .any(|p| p == std::path::Component::ParentDir)
    {
        return Err(invalid("Choose a folder below the drive root."));
    }
    let canonical = path.canonicalize()?;
    #[cfg(unix)]
    if [
        "/dev",
        "/proc",
        "/sys",
        "/usr",
        "/System",
        "/bin",
        "/sbin",
        "/etc",
        "/private/etc",
        "/boot",
    ]
    .iter()
    .any(|prefix| canonical.starts_with(prefix))
    {
        return Err(invalid("Choose a folder outside system directories."));
    }
    #[cfg(windows)]
    if [
        "SystemRoot",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramData",
    ]
    .into_iter()
    .filter_map(std::env::var_os)
    .filter_map(|dir| fs::canonicalize(dir).ok())
    .any(|dir| canonical.starts_with(dir))
    {
        return Err(invalid("Choose a folder outside system directories."));
    }
    if canonical.parent().is_none()
        || canonical.ancestors().any(|p| {
            p.file_name().is_some_and(|n| {
                matches!(
                    n.to_string_lossy().to_lowercase().as_str(),
                    "filepika backups" | "$recycle.bin" | ".trash" | ".git"
                )
            })
        })
    {
        return Err(invalid("Choose a folder outside protected storage."));
    }
    let root = Arc::new(Root {
        path: path.to_owned(),
        canonical,
    });
    let mut report = Report::default();
    // Newer activity elsewhere under the same app rules out a stale cache.
    let mut active = std::collections::HashSet::new();
    let app = |item: &Path| {
        item.strip_prefix(path)
            .ok()?
            .iter()
            .next()
            .map(|s| s.to_owned())
    };
    let mut stack = vec![(path.to_owned(), 0, scope == Scope::Cache)];
    let now = SystemTime::now();
    let mut visited = 0;
    'scan: while let Some((dir, depth, cache)) = stack.pop() {
        c.check()?;
        c.file(&dir);
        let entries = match metadata(&dir).and_then(|_| fs::read_dir(&dir)) {
            Ok(d) => d,
            Err(e) if depth == 0 => return Err(e),
            Err(_) => {
                report.skipped += 1;
                continue;
            }
        };
        let mut empty = true;
        for entry in entries {
            empty = false;
            c.check()?;
            visited += 1;
            if visited % 128 == 0 {
                c.progress.lock().unwrap().item = visited
            }
            let Ok(entry) = entry else {
                report.skipped += 1;
                continue;
            };
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().to_lowercase();
            if protected(&name) {
                continue;
            }
            let Ok(m) = metadata(&path) else {
                report.skipped += 1;
                continue;
            };
            if !eligible(&m) {
                continue;
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if m.dev() != meta.dev() {
                    continue;
                }
            }
            if m.is_dir() {
                let cache = cache || cache_dir(&name);
                if scope == Scope::AppData && !cache && depth >= 6 {
                    continue;
                }
                stack.push((path, depth + 1, cache));
                continue;
            }
            let Ok(modified) = m.modified() else {
                report.skipped += 1;
                continue;
            };
            let days = now.duration_since(modified).unwrap_or_default().as_secs() / DAY;
            if matches!(scope, Scope::AppData | Scope::Cache)
                && days < 180
                && let Some(key) = app(&path)
            {
                active.insert(key);
            }
            let Some(kind) = classify(scope, &name, days, m.len(), cache) else {
                continue;
            };
            let Ok(guard) = identity(&path) else {
                report.skipped += 1;
                continue;
            };
            report.items.push(Candidate {
                root: root.clone(),
                path,
                guard,
                modified,
                kind,
                bytes: m.len(),
                days,
            });
            if report.items.len() >= LIMIT {
                report.limited = true;
                break 'scan;
            }
        }
        if empty
            && depth > 0
            && matches!(scope, Scope::Folder | Scope::Downloads)
            && let Ok(guard) = identity(&dir)
            && let Ok(modified) = metadata(&dir).and_then(|m| m.modified())
        {
            report.items.push(Candidate {
                root: root.clone(),
                path: dir,
                guard,
                modified,
                kind: Kind::Empty,
                bytes: 0,
                days: now.duration_since(modified).unwrap_or_default().as_secs() / DAY,
            });
            if report.items.len() >= LIMIT {
                report.limited = true;
                break;
            }
        }
    }
    c.check()?;
    for item in &mut report.items {
        if item.kind == Kind::StaleCache
            && (report.limited
                || item.path.parent() == Some(path)
                || app(&item.path).is_some_and(|key| active.contains(&key)))
        {
            item.kind = Kind::Cache;
        }
    }
    report
        .items
        .sort_unstable_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.path.cmp(&b.path)));
    Ok(report)
}

impl Candidate {
    fn validate(&self) -> io::Result<()> {
        let changed = || invalid("Changed since scan. Scan again.");
        let parent = self.path.parent().ok_or_else(changed)?;
        let relative = parent
            .strip_prefix(&self.root.path)
            .map_err(|_| changed())?;
        if parent.canonicalize()? != self.root.canonical.join(relative) {
            return Err(changed());
        }
        let mut dir = self.root.path.clone();
        metadata(&dir)?;
        for part in relative {
            dir.push(part);
            metadata(&dir)?;
        }
        let m = metadata(&self.path)?;
        if !eligible(&m) || m.modified()? != self.modified || identity(&self.path)? != self.guard {
            return Err(changed());
        }
        if self.kind == Kind::Empty {
            if !m.is_dir() || fs::read_dir(&self.path)?.next().is_some() {
                return Err(changed());
            }
        } else if !m.is_file() || m.len() != self.bytes {
            return Err(changed());
        }
        Ok(())
    }
}
#[derive(Default)]
pub struct Outcome {
    pub moved: Vec<PathBuf>,
    pub bytes: u64,
    pub skipped: Vec<(PathBuf, String)>,
    pub remaining: usize,
}
pub fn trash_selected(items: &[Candidate], c: &Control) -> Outcome {
    apply(items, c, |p| trash::delete(p).map_err(io::Error::other))
}
fn apply(
    items: &[Candidate],
    c: &Control,
    mut send: impl FnMut(&Path) -> io::Result<()>,
) -> Outcome {
    let mut result = Outcome::default();
    for (i, item) in items.iter().enumerate() {
        if c.cancelled() {
            result.remaining = items.len() - i;
            break;
        }
        c.file(&item.path);
        c.progress.lock().unwrap().item = i + 1;
        let valid = item.validate();
        if c.cancelled() {
            result.remaining = items.len() - i;
            break;
        }
        match valid.and_then(|_| send(&item.path)) {
            Ok(()) => {
                result.moved.push(item.path.clone());
                result.bytes = result.bytes.saturating_add(item.bytes);
            }
            Err(e) => result.skipped.push((item.path.clone(), e.to_string())),
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    fn old(path: &Path, days: u64) {
        fs::File::create_new(path)
            .unwrap()
            .set_modified(SystemTime::now() - std::time::Duration::from_secs(DAY * days))
            .unwrap();
    }
    #[test]
    fn scopes_do_not_overlap_or_include_fresh_files() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path();
        let cache = root.join("App/Cache");
        fs::create_dir_all(&cache).unwrap();
        old(&cache.join("a"), 180);
        old(&cache.join("b"), 30);
        old(&cache.join("new"), 1);
        old(&root.join("unfinished.part"), 7);
        old(&root.join("personal.pdf"), 90);
        old(&root.join(".hidden.tmp"), 90);
        fs::create_dir(root.join("empty")).unwrap();
        let scan_as = |scope| scan(root, scope, &Control::default()).unwrap().items;
        let items = scan_as(Scope::AppData);
        assert_eq!(items.len(), 2);
        assert!(items.iter().all(|f| f.kind == Kind::Cache));
        assert_eq!(scan_as(Scope::Folder).len(), 2);
        assert_eq!(scan_as(Scope::Downloads).len(), 5);
        assert_eq!(scan_as(Scope::Temp).len(), 4);
        fs::create_dir_all(root.join("OldApp/Cache")).unwrap();
        old(&root.join("OldApp/Cache/old"), 181);
        assert_eq!(
            scan_as(Scope::AppData)
                .iter()
                .filter(|f| f.kind == Kind::StaleCache)
                .count(),
            1
        );
        assert_eq!(
            classify(Scope::Folder, "disk.img", 90, 100 * 1024 * 1024, false),
            Some(Kind::Large)
        );
        assert_eq!(
            classify(Scope::Folder, "disk.img", 89, u64::MAX, false),
            None
        );
    }
    #[test]
    fn rechecks_modified_files_and_empty_folders() {
        let t = tempfile::tempdir().unwrap();
        let root = t.path();
        let file = root.join("aged.tmp");
        old(&file, 10);
        fs::create_dir(root.join("empty")).unwrap();
        let c = Control::default();
        let items = scan(root, Scope::Folder, &c).unwrap().items;
        assert_eq!(items.len(), 2);
        fs::write(&file, "new").unwrap();
        fs::write(root.join("empty/important"), "keep").unwrap();
        let result = apply(&items, &c, |_| panic!("changed item reached Trash"));
        assert_eq!(result.skipped.len(), 2);
    }
    #[test]
    fn partial_results_and_cancellation() {
        let t = tempfile::tempdir().unwrap();
        for i in 0..3 {
            old(&t.path().join(format!("{i}.tmp")), 9)
        }
        let c = Control::default();
        let items = scan(t.path(), Scope::Folder, &c).unwrap().items;
        let result = apply(&items, &c, |p| {
            if p.ends_with("0.tmp") {
                return Err(io::Error::other("Busy"));
            }
            c.cancel();
            Ok(())
        });
        assert_eq!(
            (result.moved.len(), result.skipped.len(), result.remaining),
            (1, 1, 1)
        );
        assert!(scan(t.path(), Scope::Folder, &c).is_err());
    }
    #[cfg(unix)]
    #[test]
    fn avoids_linked_files_and_directories() {
        let t = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let target = other.path().join("old.tmp");
        old(&target, 30);
        std::os::unix::fs::symlink(other.path(), t.path().join("linked")).unwrap();
        fs::hard_link(target, t.path().join("hard.tmp")).unwrap();
        assert!(
            scan(t.path(), Scope::Folder, &Control::default())
                .unwrap()
                .items
                .is_empty()
        );
    }
}
