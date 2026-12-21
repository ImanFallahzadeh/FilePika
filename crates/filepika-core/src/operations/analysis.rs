use super::*;
use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Usage,
    Duplicates,
}

#[derive(Default)]
pub struct Entry {
    pub path: PathBuf,
    pub bytes: u64,
    pub parent: Option<usize>,
    pub children: Option<Vec<usize>>,
}

#[derive(Default)]
pub struct Report {
    pub entries: Vec<Entry>,
    pub files: usize,
    pub skipped: usize,
    pub groups: usize,
    // Group number and file index, flattened for virtual scrolling.
    pub matches: Vec<(usize, usize)>,
}

pub fn scan(root: &Path, mode: Mode, control: &Control) -> io::Result<Report> {
    control.check()?;
    if !metadata(root)?.is_dir() {
        return Err(invalid("Choose a folder to scan."));
    }
    let mut report = Report::default();
    report.entries.push(Entry {
        path: root.to_owned(),
        children: Some(vec![]),
        ..Default::default()
    });
    let mut pending = vec![0usize];
    while let Some(parent) = pending.pop() {
        control.check()?;
        let path = &report.entries[parent].path;
        control.file(path);
        let dir = match metadata(path).and_then(|_| fs::read_dir(path)) {
            Ok(d) => d,
            Err(e) if parent == 0 => return Err(e),
            Err(_) => {
                report.skipped += 1;
                continue;
            }
        };
        let mut children = vec![];
        for item in dir {
            control.check()?;
            let Ok((path, meta)) = item.and_then(|entry| {
                let path = entry.path();
                metadata(&path).map(|m| (path, m))
            }) else {
                report.skipped += 1;
                continue;
            };
            let index = report.entries.len();
            children.push(index);
            if meta.is_dir() {
                pending.push(index);
            } else {
                report.files += 1;
                control.progress.lock().unwrap().item = report.files;
            }
            report.entries.push(Entry {
                path,
                bytes: if meta.is_file() { meta.len() } else { 0 },
                parent: Some(parent),
                children: meta.is_dir().then(Vec::new),
            });
        }
        report.entries[parent].children = Some(children);
    }
    // Parents always precede descendants. Aggregate each file exactly once.
    for id in (0..report.entries.len()).rev() {
        control.check()?;
        if let Some(mut children) = report.entries[id].children.take() {
            children.sort_unstable_by_key(|&i| std::cmp::Reverse(report.entries[i].bytes));
            report.entries[id].bytes = children
                .iter()
                .fold(0u64, |n, &i| n.saturating_add(report.entries[i].bytes));
            report.entries[id].children = Some(children);
        }
    }
    if mode == Mode::Duplicates {
        report.find_duplicates(control)?;
    }
    Ok(report)
}

fn digest(entry: &Entry, buf: &mut [u8], control: &Control) -> io::Result<[u8; 32]> {
    control.file(&entry.path);
    let before = metadata(&entry.path)?;
    if !before.is_file() || before.len() != entry.bytes {
        return Err(invalid("File changed during scan."));
    }
    let mut input = fs::File::open(&entry.path)?;
    {
        let mut progress = control.progress.lock().unwrap();
        progress.size = entry.bytes;
        progress.bytes = 0;
    }
    let mut hash = Sha256::new();
    let mut read = 0u64;
    loop {
        control.check()?;
        let n = input.read(buf)?;
        if n == 0 {
            break;
        }
        read += n as u64;
        control.progress.lock().unwrap().bytes = read;
        if read > entry.bytes {
            return Err(invalid("File changed during scan."));
        }
        hash.update(&buf[..n]);
    }
    let after = metadata(&entry.path)?;
    if read != entry.bytes || after.len() != read || before.modified().ok() != after.modified().ok()
    {
        return Err(invalid("File changed during scan."));
    }
    Ok(hash.finalize().into())
}

impl Report {
    fn find_duplicates(&mut self, control: &Control) -> io::Result<()> {
        let mut sizes = HashMap::new();
        for entry in &self.entries {
            if entry.children.is_none() && entry.bytes > 0 {
                *sizes.entry(entry.bytes).or_insert(0usize) += 1;
            }
        }
        let mut groups = HashMap::new();
        let mut buf = vec![0; 256 * 1024];
        for (index, entry) in self.entries.iter().enumerate() {
            control.check()?;
            if entry.children.is_some() || entry.bytes == 0 || sizes[&entry.bytes] < 2 {
                continue;
            }
            match digest(entry, &mut buf, control) {
                Ok(hash) => groups
                    .entry((entry.bytes, hash))
                    .or_insert_with(Vec::new)
                    .push(index),
                Err(_) => {
                    control.check()?;
                    self.skipped += 1;
                }
            }
        }
        let mut matches: Vec<_> = groups.into_values().filter(|v| v.len() > 1).collect();
        for group in &mut matches {
            group.sort_unstable_by_key(|&i| &self.entries[i].path);
        }
        matches.sort_unstable_by_key(|g| {
            let e = &self.entries[g[0]];
            (std::cmp::Reverse(e.bytes), &e.path)
        });
        self.groups = matches.len();
        for (i, group) in matches.into_iter().enumerate() {
            self.matches
                .extend(group.into_iter().map(|entry| (i + 1, entry)));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn totals_include_hidden_and_rank_subfolders() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir_all(root.join("sub/empty")).unwrap();
        fs::write(root.join("sub/.file"), "abcd").unwrap();
        fs::write(root.join("a"), "xyz").unwrap();
        let r = scan(root, Mode::Usage, &Control::default()).unwrap();
        assert_eq!((r.files, r.entries[0].bytes, r.skipped), (2, 7, 0));
        let sub = r.entries[0].children.as_ref().unwrap()[0];
        assert_eq!(r.entries[sub].bytes, 4);
        assert_eq!(r.entries[sub].children.as_ref().unwrap().len(), 2);
        assert!(r.matches.is_empty());
    }

    #[test]
    fn groups_content_across_names_and_skips_empty_files() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::create_dir(root.join("sub")).unwrap();
        for (name, data) in [
            ("a", "abc"),
            ("sub/b", "abc"),
            ("c", "abd"),
            ("d", ""),
            ("e", ""),
            ("f", "aa"),
            ("g", "aa"),
        ] {
            fs::write(root.join(name), data).unwrap();
        }
        let r = scan(root, Mode::Duplicates, &Control::default()).unwrap();
        assert_eq!(r.groups, 2);
        assert_eq!(
            r.matches
                .iter()
                .map(|&(g, i)| (g, r.entries[i].bytes))
                .collect::<Vec<_>>(),
            [(1, 3), (1, 3), (2, 2), (2, 2)]
        );
        let c = Control::default();
        c.cancel();
        assert_eq!(
            scan(root, Mode::Usage, &c).err().unwrap().kind(),
            io::ErrorKind::Interrupted
        );
    }
}
