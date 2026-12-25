use crate::{Entry, Listing};
pub mod instant;
use jiff::{Timestamp, civil::Date, tz::TimeZone};
use std::{
    cmp::Ordering,
    fs,
    path::Path,
    time::{Instant, SystemTime},
};

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sort {
    #[default]
    Name,
    Size,
    Kind,
    Modified,
}
impl Sort {
    pub fn label(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::Size => "Size",
            Self::Kind => "Type",
            Self::Modified => "Modified",
        }
    }
    pub fn apply(self, listing: &Listing, indices: &mut [usize], descending: bool) {
        indices.sort_unstable_by(|&i, &j| {
            let a = &listing.entries[i];
            let b = &listing.entries[j];
            b.folder.cmp(&a.folder).then_with(|| {
                let order = match self {
                    Self::Name => Ordering::Equal,
                    Self::Size => a.size.cmp(&b.size),
                    Self::Kind => extension(a).cmp(extension(b)),
                    Self::Modified => a.modified.cmp(&b.modified),
                }
                .then_with(|| a.key.cmp(&b.key))
                .then_with(|| a.path.cmp(&b.path));
                if descending { order.reverse() } else { order }
            })
        })
    }
}
fn extension(e: &Entry) -> &str {
    if e.folder {
        ""
    } else {
        Path::new(&e.key)
            .extension()
            .and_then(|v| v.to_str())
            .unwrap_or("")
    }
}

pub fn local_date(time: SystemTime) -> Option<Date> {
    Some(
        Timestamp::try_from(time)
            .ok()?
            .to_zoned(TimeZone::system())
            .date(),
    )
}
pub fn local_time(time: SystemTime) -> Option<String> {
    Some(
        Timestamp::try_from(time)
            .ok()?
            .to_zoned(TimeZone::system())
            .strftime("%Y-%m-%d %H:%M:%S")
            .to_string(),
    )
}

#[derive(Default)]
pub struct Query {
    words: Vec<String>,
    extensions: Vec<String>,
    sizes: Vec<(Ordering, u64)>,
    after: Option<Date>,
    before: Option<Date>,
}
impl Query {
    pub fn parse(text: &str) -> Result<Self, &'static str> {
        let mut query = Self::default();
        for term in text.to_lowercase().split_whitespace() {
            if let Some(rest) = term.strip_prefix("ext:") {
                for ext in rest.split(',') {
                    let ext = ext.trim_start_matches('.');
                    if ext.is_empty() {
                        return Err("Try ext:png,jpg");
                    }
                    query.extensions.push(ext.to_owned());
                }
            } else if let Some(rest) = term.strip_prefix("size:") {
                let (order, value) = if let Some(s) = rest.strip_prefix('>') {
                    (Ordering::Greater, s)
                } else if let Some(s) = rest.strip_prefix('<') {
                    (Ordering::Less, s)
                } else {
                    (Ordering::Equal, rest)
                };
                let (digits, unit) = value.split_at(
                    value
                        .find(|ch: char| !ch.is_ascii_digit())
                        .unwrap_or(value.len()),
                );
                let factor = match unit {
                    "" | "b" => 1,
                    "kb" => 1000,
                    "mb" => 1_000_000,
                    "gb" => 1_000_000_000,
                    "kib" => 1024,
                    "mib" => 1024 * 1024,
                    "gib" => 1024 * 1024 * 1024,
                    _ => return Err("Try size:>5mb or size:<100kb"),
                };
                query.sizes.push((
                    order,
                    digits
                        .parse::<u64>()
                        .ok()
                        .and_then(|n| n.checked_mul(factor))
                        .ok_or("Try size:>5mb or size:<100kb")?,
                ));
            } else if let Some(s) = term.strip_prefix("after:") {
                query.after = Some(s.parse().map_err(|_| "Try after:2026-01-01")?);
            } else if let Some(s) = term.strip_prefix("before:") {
                query.before = Some(s.parse().map_err(|_| "Try before:2026-12-31")?);
            } else {
                query.words.push(term.to_owned())
            }
        }
        Ok(query)
    }
    fn matches(&self, e: &Entry) -> bool {
        if !self.words.iter().all(|w| e.key.contains(w))
            || (!self.extensions.is_empty() && !self.extensions.iter().any(|v| v == extension(e)))
            || !self
                .sizes
                .iter()
                .all(|(op, n)| e.size.is_some_and(|size| size.cmp(n) == *op))
        {
            return false;
        }
        if self.after.is_none() && self.before.is_none() {
            return true;
        }
        e.modified.and_then(local_date).is_some_and(|date| {
            self.after.is_none_or(|d| date >= d) && self.before.is_none_or(|d| date < d)
        })
    }
}

pub fn is_link(m: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    m.is_symlink()
}

#[derive(Default, Debug)]
pub struct Totals {
    pub bytes: u64,
    pub files: usize,
    pub folders: usize,
    pub skipped: usize,
}

// Iterative traversal shared by search and Properties. Never descend through links.
pub fn walk(
    root: &Path,
    hidden: bool,
    cancelled: impl Fn() -> bool,
    visit: impl FnMut(Entry) -> bool,
) -> Totals {
    walk_filtered(root, hidden, cancelled, |_| true, visit)
}

fn walk_filtered(
    root: &Path,
    hidden: bool,
    cancelled: impl Fn() -> bool,
    descend: impl Fn(&Path) -> bool,
    mut visit: impl FnMut(Entry) -> bool,
) -> Totals {
    let mut totals = Totals::default();
    let mut pending = vec![root.to_owned()];
    while let Some(dir) = pending.pop() {
        if cancelled() {
            break;
        }
        let Ok(items) = fs::read_dir(&dir) else {
            totals.skipped += 1;
            continue;
        };
        for result in items {
            if cancelled() {
                return totals;
            }
            let Ok(item) = result else {
                totals.skipped += 1;
                continue;
            };
            let Ok(m) = item.metadata() else {
                totals.skipped += 1;
                continue;
            };
            if is_link(&m) || (!m.is_file() && !m.is_dir()) {
                totals.skipped += 1;
                continue;
            }
            let entry = Entry::from_item(item, Some(m));
            if !hidden && entry.hidden {
                continue;
            }
            if entry.folder {
                if !descend(&entry.path) {
                    continue;
                }
                totals.folders += 1;
                pending.push(entry.path.clone());
            } else {
                totals.files += 1;
                totals.bytes = totals.bytes.saturating_add(entry.size.unwrap_or_default());
            }
            if !visit(entry) {
                return totals;
            }
        }
    }
    totals
}
pub const LIMIT: usize = 10_000;
impl Query {
    pub fn scan(
        &self,
        root: &Path,
        hidden: bool,
        cancelled: impl Fn() -> bool,
        mut send: impl FnMut(Vec<Entry>),
    ) -> Totals {
        let mut found = 0;
        let mut batch = vec![];
        let mut last = Instant::now();
        let totals = walk(root, hidden, cancelled, |e| {
            if self.matches(&e) {
                batch.push(e);
                found += 1;
            }
            if !batch.is_empty()
                && (found == 1 || batch.len() >= 256 || last.elapsed().as_millis() >= 80)
            {
                send(std::mem::take(&mut batch));
                last = Instant::now();
            }
            found < LIMIT
        });
        if !batch.is_empty() {
            send(batch)
        }
        totals
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recursive_filters_and_size_totals() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir_all(root.join("a/b")).unwrap();
        fs::create_dir(root.join(".private")).unwrap();
        fs::write(root.join("a/b/Annual REPORT.PDF"), vec![0; 1025]).unwrap();
        fs::write(root.join("report.pdf"), vec![0; 1024]).unwrap();
        fs::write(root.join("report.csv"), vec![0; 2000]).unwrap();
        fs::write(root.join(".private/report.pdf"), vec![0; 1500]).unwrap();
        let query = Query::parse(
            "report ext:pdf,png size:>1KiB size:<2kb after:2000-01-01 before:2200-01-01",
        )
        .unwrap();
        let mut paths = vec![];
        let totals = query.scan(
            root,
            false,
            || false,
            |v| paths.extend(v.into_iter().map(|e| e.path)),
        );
        assert_eq!(paths, [root.join("a/b/Annual REPORT.PDF")]);
        assert_eq!((totals.files, totals.folders, totals.bytes), (3, 2, 4049));
        let totals = walk(root, true, || false, |_| true);
        assert_eq!((totals.files, totals.folders, totals.bytes), (4, 3, 5549));
        assert_eq!(walk(root, true, || true, |_| panic!()).files, 0);
        for term in [
            "ext:",
            "before:2026-02-30",
            "size:>",
            "size:999999999999999999gb",
        ] {
            assert!(Query::parse(term).is_err());
        }
    }
    #[test]
    fn sort_and_local_date_boundaries() {
        let tmp = tempfile::tempdir().unwrap();
        for (n, size) in [("a.TXT", 30), ("b.csv", 20), ("c.jpg", 10)] {
            fs::write(tmp.path().join(n), vec![1; size]).unwrap();
        }
        let mut list = Listing::read(tmp.path()).unwrap();
        let mut visible = list.visible("", false);
        Sort::Kind.apply(&list, &mut visible, false);
        assert_eq!(visible, [1, 2, 0]);
        Sort::Size.apply(&list, &mut visible, false);
        assert_eq!(visible, [2, 1, 0]);
        let date = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1234567890);
        list.entries[0].modified = Some(date);
        Sort::Modified.apply(&list, &mut visible, true);
        assert_eq!(visible.last(), Some(&0));
        let day = local_date(date).unwrap();
        assert!(
            Query::parse(&format!("after:{day}"))
                .unwrap()
                .matches(&list.entries[0])
        );
        assert!(
            !Query::parse(&format!("before:{day}"))
                .unwrap()
                .matches(&list.entries[0])
        );
    }
    #[cfg(unix)]
    #[test]
    fn skips_link_cycles() {
        let tmp = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(tmp.path(), tmp.path().join("cycle")).unwrap();
        assert_eq!(walk(tmp.path(), true, || false, |_| panic!()).skipped, 1);
    }
}
