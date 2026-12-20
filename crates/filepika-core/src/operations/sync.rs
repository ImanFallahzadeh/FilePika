use super::*;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Difference {
    Left,
    Right,
    Content,
    Type,
}

pub struct Comparison {
    pub rows: Vec<(PathBuf, Difference)>,
    pub identical: usize,
    pub to_right: Vec<Step>,
    pub to_left: Vec<Step>,
}

// Compare entire directories, independent of UI filters. A missing subtree
// becomes one staged copy, including hidden files and empty directories.
pub fn compare(left: &Path, right: &Path, c: &Control) -> io::Result<Comparison> {
    if !metadata(left)?.is_dir() || !metadata(right)?.is_dir() {
        return Err(invalid("Choose two folders."));
    }
    check_destination(left, right)?;
    check_destination(right, left)?;
    let mut result = Comparison {
        rows: vec![],
        identical: 0,
        to_right: vec![],
        to_left: vec![],
    };
    let mut pending = vec![PathBuf::new()];
    while let Some(relative) = pending.pop() {
        c.check()?;
        let dirs = [left.join(&relative), right.join(&relative)];
        let mut entries = BTreeMap::new();
        for (side, dir) in dirs.iter().enumerate() {
            metadata(dir)?;
            for item in fs::read_dir(dir)? {
                c.check()?;
                let item = item?;
                entries.entry(item.file_name()).or_insert([None, None])[side] =
                    Some(metadata(&item.path())?);
            }
        }
        for (name, pair) in entries {
            c.check()?;
            let path = relative.join(&name);
            let difference = match pair {
                [Some(a), Some(b)] if a.is_dir() != b.is_dir() => Difference::Type,
                [Some(a), Some(_)] if a.is_dir() => {
                    pending.push(path);
                    continue;
                }
                [Some(a), Some(b)] => {
                    if a.len() == b.len()
                        && walk(&dirs[0].join(&name), None, c)?
                            == walk(&dirs[1].join(&name), None, c)?
                    {
                        result.identical += 1;
                        continue;
                    }
                    Difference::Content
                }
                missing => {
                    let side = usize::from(missing[0].is_none());
                    let source = dirs[side].join(&name);
                    let parent = dirs[1 - side].clone();
                    // A case or normalization alias may exist on the other volume.
                    if parent.join(&name).try_exists()? {
                        return Err(invalid(
                            "Ambiguous names across filesystems. Resolve case differences first.",
                        ));
                    }
                    let mut step = Step::from(Operation::Paste {
                        source: source.clone(),
                        parent: parent.clone(),
                        mode: Transfer::Copy,
                    });
                    step.guard = Some(identity(&parent)?);
                    step.fingerprint = Some(walk(&source, None, c)?);
                    if side == 0 {
                        result.to_right.push(step);
                        Difference::Left
                    } else {
                        result.to_left.push(step);
                        Difference::Right
                    }
                }
            };
            result.rows.push((path, difference));
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recursive_additive_sync_in_both_directions() {
        let l = tempfile::tempdir().unwrap();
        let r = tempfile::tempdir().unwrap();
        let (left, right) = (l.path(), r.path());
        for root in [left, right] {
            fs::create_dir(root.join("common")).unwrap();
            fs::write(root.join("common/same"), "same").unwrap();
        }
        fs::write(left.join("common/a"), "left").unwrap();
        fs::create_dir_all(right.join("extra/empty")).unwrap();
        fs::write(right.join("extra/.hidden"), "hidden").unwrap();
        fs::write(left.join("conflict"), "aaa").unwrap();
        fs::write(right.join("conflict"), "bbb").unwrap();
        fs::create_dir(left.join("type")).unwrap();
        fs::write(right.join("type"), "file").unwrap();
        let c = Control::default();
        let diff = compare(left, right, &c).unwrap();
        assert_eq!(
            (
                diff.identical,
                diff.rows.len(),
                diff.to_left.len(),
                diff.to_right.len()
            ),
            (1, 4, 1, 1)
        );
        for step in diff.to_right.iter().chain(&diff.to_left) {
            assert!(step.run(1, &c).unwrap().is_some());
        }
        assert!(left.join("extra/empty").is_dir());
        assert_eq!(
            fs::read_to_string(left.join("extra/.hidden")).unwrap(),
            "hidden"
        );
        assert_eq!(fs::read_to_string(right.join("common/a")).unwrap(), "left");
        assert_eq!(fs::read_to_string(right.join("conflict")).unwrap(), "bbb");
        let diff = compare(left, right, &c).unwrap();
        assert_eq!(
            diff.rows,
            vec![
                ("conflict".into(), Difference::Content),
                ("type".into(), Difference::Type)
            ]
        );
    }

    #[test]
    fn rejects_overlap_cancellation_and_stale_plans() {
        let l = tempfile::tempdir().unwrap();
        let r = tempfile::tempdir().unwrap();
        let (left, right) = (l.path(), r.path());
        let c = Control::default();
        fs::create_dir(left.join("nested")).unwrap();
        assert!(compare(left, left, &c).is_err());
        assert!(compare(&left.join("nested"), left, &c).is_err());
        fs::write(left.join("a"), "old").unwrap();
        let diff = compare(left, right, &c).unwrap();
        fs::write(left.join("a"), "new").unwrap();
        assert!(diff.to_right[0].run(1, &c).is_err());
        assert!(!right.join("a").exists());
        let diff = compare(left, right, &c).unwrap();
        fs::write(right.join("a"), "keep").unwrap();
        assert!(diff.to_right[0].run(1, &c).is_err());
        assert_eq!(fs::read_to_string(right.join("a")).unwrap(), "keep");
        c.cancel();
        assert_eq!(
            compare(left, right, &c).err().unwrap().kind(),
            io::ErrorKind::Interrupted
        );
    }
}
