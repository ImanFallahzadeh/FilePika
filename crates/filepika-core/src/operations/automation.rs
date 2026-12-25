use super::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule {
    pub source: PathBuf,
    pub target: PathBuf,
    pub extensions: Vec<String>,
    pub moving: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Stamp {
    id: Identity,
    bytes: u64,
    modified: std::time::SystemTime,
}
impl Stamp {
    pub(super) fn read(path: &Path) -> io::Result<Self> {
        let m = metadata(path)?;
        if !m.is_file() {
            return Err(invalid("Expected a regular file."));
        }
        Ok(Self {
            id: identity(path)?,
            bytes: m.len(),
            modified: m.modified()?,
        })
    }
}

pub struct Scan {
    source: Identity,
    target: Identity,
    files: BTreeMap<PathBuf, Stamp>,
    occupied: HashSet<PathBuf>,
}

impl Rule {
    pub fn new(source: PathBuf, target: PathBuf, text: &str, moving: bool) -> io::Result<Self> {
        let mut extensions: Vec<_> = text
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|s| !s.is_empty())
            .map(|s| s.trim_start_matches('.').to_lowercase())
            .collect();
        extensions.sort();
        extensions.dedup();
        if extensions.is_empty()
            || extensions.len() > 32
            || extensions.iter().any(|s| {
                s.is_empty()
                    || s.len() > 32
                    || !s
                        .chars()
                        .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_'))
            })
        {
            return Err(invalid("Enter extensions like pdf, jpg or png."));
        }
        if !source.is_absolute()
            || !target.is_absolute()
            || source.to_str().is_none()
            || target.to_str().is_none()
        {
            return Err(invalid("Choose two absolute Unicode folder paths."));
        }
        Ok(Self {
            source,
            target,
            extensions,
            moving,
        })
    }

    pub fn scan(&self) -> io::Result<Scan> {
        for dir in [&self.source, &self.target] {
            if !metadata(dir)?.is_dir() {
                return Err(invalid("Choose two folders."));
            }
        }
        if same_file::is_same_file(&self.source, &self.target)? {
            return Err(invalid("Choose different source and destination folders."));
        }
        let mut scan = Scan {
            source: identity(&self.source)?,
            target: identity(&self.target)?,
            files: BTreeMap::new(),
            occupied: HashSet::new(),
        };
        for entry in fs::read_dir(&self.source)? {
            let entry = entry?;
            let path = entry.path();
            if entry.file_name().to_string_lossy().starts_with('.')
                || !path
                    .extension()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| self.extensions.contains(&s.to_lowercase()))
            {
                continue;
            }
            if !entry.file_type()?.is_file() {
                continue;
            }
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if entry.metadata()?.file_attributes() & (2 | 4 | 0x400) != 0 {
                    continue;
                }
            }
            let stamp = match Stamp::read(&path) {
                Ok(stamp) => stamp,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e),
            };
            match fs::symlink_metadata(self.target.join(entry.file_name())) {
                Ok(_) => {
                    scan.occupied.insert(path);
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    scan.files.insert(path, stamp);
                }
                Err(e) => return Err(e),
            }
        }
        Ok(scan)
    }
}

impl Scan {
    pub fn skipped(&self) -> usize {
        self.occupied.len()
    }
    pub fn paths(&self) -> impl ExactSizeIterator<Item = &PathBuf> {
        self.files.keys()
    }
    fn step(&self, rule: &Rule, path: &Path, stamp: &Stamp) -> Step {
        let mut step = Step::from(Operation::Paste {
            source: path.to_owned(),
            parent: rule.target.clone(),
            mode: if rule.moving {
                Transfer::Cut
            } else {
                Transfer::Copy
            },
        });
        step.guard = Some(self.target.clone());
        step.watched = Some(stamp.clone());
        step
    }
    pub fn jobs(&self, rule: &Rule) -> Vec<Step> {
        self.files
            .iter()
            .map(|(p, s)| self.step(rule, p, s))
            .collect()
    }
}

pub struct Watch {
    pub rule: Rule,
    last: Scan,
    pending: HashSet<PathBuf>,
}
impl Watch {
    pub fn new(rule: Rule, baseline: Scan) -> Self {
        Self {
            rule,
            last: baseline,
            pending: HashSet::new(),
        }
    }
    pub fn reset(&mut self, next: Scan) -> io::Result<()> {
        self.verify_folders(&next)?;
        self.pending.clear();
        self.last = next;
        Ok(())
    }
    fn verify_folders(&self, next: &Scan) -> io::Result<()> {
        if self.last.source != next.source || self.last.target != next.target {
            return Err(invalid("A watched folder was replaced."));
        }
        Ok(())
    }
    // Existing items form the baseline. A new file must be unchanged for
    // two consecutive observations. Never act on an occupied destination.
    pub fn advance(&mut self, next: Scan) -> io::Result<Vec<Step>> {
        self.verify_folders(&next)?;
        let mut jobs = vec![];
        self.pending.retain(|path| next.files.contains_key(path));
        for (path, stamp) in &next.files {
            match self.last.files.get(path) {
                None if !self.last.occupied.contains(path) => {
                    self.pending.insert(path.clone());
                }
                Some(old) if old == stamp && self.pending.remove(path) => {
                    jobs.push(next.step(&self.rule, path, stamp));
                }
                _ => {}
            }
        }
        self.last = next;
        Ok(jobs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preview_skips_occupied_and_guards_changes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let target = root.join("out");
        fs::create_dir(&target).unwrap();
        for name in ["one.PDF", "two.pdf", "ignored.txt", ".secret.pdf"] {
            fs::write(root.join(name), "ok").unwrap();
        }
        fs::write(target.join("two.pdf"), "keep").unwrap();
        let rule = Rule::new(root.into(), target.clone(), "pdf, .PDF", true).unwrap();
        let scan = rule.scan().unwrap();
        assert_eq!(scan.skipped(), 1);
        let jobs = scan.jobs(&rule);
        assert_eq!(jobs.len(), 1);
        fs::write(root.join("one.PDF"), "modified").unwrap();
        assert!(jobs[0].run(1, &Control::default()).is_err());
        assert_eq!(fs::read_to_string(target.join("two.pdf")).unwrap(), "keep");
        assert!(Rule::new(root.into(), root.into(), "*", false).is_err());
        assert!(
            Rule::new(root.into(), root.into(), "pdf", false)
                .unwrap()
                .scan()
                .is_err()
        );
    }
    #[test]
    fn new_files_settle_once_and_can_be_undone() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let target = root.join("sorted");
        fs::create_dir(&target).unwrap();
        fs::write(root.join("existing.txt"), "old").unwrap();
        let rule = Rule::new(root.into(), target.clone(), "txt", true).unwrap();
        let mut watch = Watch::new(rule.clone(), rule.scan().unwrap());
        let file = root.join("new.txt");
        fs::write(&file, "start").unwrap();
        assert!(watch.advance(rule.scan().unwrap()).unwrap().is_empty());
        fs::write(&file, "complete").unwrap();
        assert!(watch.advance(rule.scan().unwrap()).unwrap().is_empty());
        let jobs = watch.advance(rule.scan().unwrap()).unwrap();
        assert_eq!(jobs.len(), 1);
        let undo = jobs[0].run(1, &Control::default()).unwrap().unwrap();
        assert!(target.join("new.txt").exists());
        assert!(watch.advance(rule.scan().unwrap()).unwrap().is_empty());
        undo.run(1, &Control::default()).unwrap();
        assert!(file.exists());
    }
}
