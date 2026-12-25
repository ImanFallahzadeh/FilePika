use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Replace,
    KeepBoth,
    Skip,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Snapshot {
    id: Identity,
    modified: Option<std::time::SystemTime>,
    len: u64,
}
fn snapshot(path: &Path) -> io::Result<Snapshot> {
    let m = metadata(path)?;
    Ok(Snapshot {
        id: identity(path)?,
        modified: m.modified().ok(),
        len: m.len(),
    })
}

#[derive(Clone, Debug)]
pub struct Conflict {
    pub source: PathBuf,
    pub target: PathBuf,
    pub source_bytes: u64,
    pub target_bytes: u64,
    pub source_folder: bool,
    pub target_folder: bool,
    pub replace_allowed: bool,
    previous: Snapshot,
    incoming: Snapshot,
}

fn occupied(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

impl Step {
    pub(super) fn paste_target(
        &self,
        source: &Path,
        parent: &Path,
        mode: Transfer,
    ) -> io::Result<PathBuf> {
        let name = source
            .file_name()
            .ok_or_else(|| invalid("Choose a file or folder."))?;
        self.verify(parent)?;
        check_destination(source, parent)?;
        if let Some(dir) = source.parent()
            && same_file::is_same_file(dir, parent)?
        {
            if mode == Transfer::Cut || self.guard.is_some() {
                return Err(invalid("Already in this folder."));
            }
            let mut duplicate = std::ffi::OsString::from("Copy of ");
            duplicate.push(name);
            return Ok(parent.join(duplicate));
        }
        Ok(parent.join(name))
    }

    pub fn conflict(&self) -> io::Result<Option<Conflict>> {
        let Operation::Paste {
            source,
            parent,
            mode,
        } = &self.op
        else {
            return Ok(None);
        };
        let target = self.paste_target(source, parent, *mode)?;
        if !occupied(&target)? {
            return Ok(None);
        }
        let previous = snapshot(&target)?;
        let incoming = snapshot(source)?;
        let source_folder = incoming.id.directory;
        let target_folder = previous.id.directory;
        let replace_allowed = source_folder == target_folder
            && !same_file::is_same_file(source, &target)?
            && (!target_folder || check_destination(&target, source).is_ok());
        Ok(Some(Conflict {
            source: source.clone(),
            target,
            source_folder,
            target_folder,
            source_bytes: incoming.len,
            target_bytes: previous.len,
            replace_allowed,
            previous,
            incoming,
        }))
    }

    // Returns false for a skipped job. Never carry an overwrite decision into redo.
    pub fn resolve(
        &mut self,
        conflict: &Conflict,
        choice: Choice,
        c: &Control,
    ) -> io::Result<bool> {
        let Operation::Paste {
            source,
            parent,
            mode,
        } = &self.op
        else {
            return Err(invalid("Not a transfer."));
        };
        if choice == Choice::Skip {
            return Ok(false);
        }
        if *source != conflict.source
            || self.paste_target(source, parent, *mode)? != conflict.target
            || snapshot(source)? != conflict.incoming
        {
            return Err(invalid("Source changed. Retry the transfer."));
        }
        match choice {
            Choice::Replace if conflict.replace_allowed => {
                self.replace = Some(conflict.previous.clone());
            }
            Choice::Replace => return Err(invalid("This item cannot be replaced.")),
            Choice::KeepBoth => {
                let path = &conflict.target;
                let stem = if conflict.source_folder {
                    path.file_name()
                } else {
                    path.file_stem()
                }
                .ok_or_else(|| invalid("Missing name"))?;
                for n in 2u64.. {
                    c.check()?;
                    let mut name = stem.to_owned();
                    name.push(format!(" ({n})"));
                    if !conflict.source_folder
                        && let Some(ext) = path.extension()
                    {
                        name.push(".");
                        name.push(ext);
                    }
                    let candidate = parent.join(name);
                    if !occupied(&candidate)? {
                        self.alternate = Some(candidate);
                        break;
                    }
                }
            }
            Choice::Skip => unreachable!(),
        }
        Ok(true)
    }

    pub fn destination(&self) -> Option<PathBuf> {
        match &self.op {
            Operation::Paste {
                source,
                parent,
                mode,
            } => self.alternate.clone().or_else(|| {
                let name = source.file_name()?;
                if *mode == Transfer::Copy && source.parent() == Some(parent.as_path()) {
                    let mut copy = std::ffi::OsString::from("Copy of ");
                    copy.push(name);
                    Some(parent.join(copy))
                } else {
                    Some(parent.join(name))
                }
            }),
            Operation::Create { parent, name } => Some(parent.join(name)),
            Operation::Rename { source, name } => Some(source.with_file_name(name)),
            Operation::Relocate { target, .. } => Some(target.clone()),
            _ => None,
        }
    }

    pub fn committed_operation(&self) -> Operation {
        if let Operation::Paste {
            source,
            mode: Transfer::Cut,
            ..
        } = &self.op
            && let Some(target) = &self.alternate
        {
            return Operation::Relocate {
                source: source.clone(),
                target: target.clone(),
            };
        }
        self.op.clone()
    }

    pub(super) fn publish(
        &self,
        payload: &Path,
        target: &Path,
        trash: impl FnOnce(&Path) -> io::Result<()>,
    ) -> io::Result<()> {
        let Some(expected) = &self.replace else {
            return rename_exclusive(payload, target);
        };
        let changed = || invalid("Destination changed. Retry the transfer.");
        if &snapshot(target)? != expected {
            return Err(changed());
        }
        // Windows can reuse the previous destination creation time after a rename.
        // Keep an open handle to identify the incoming item across publication.
        let incoming = same_file::Handle::from_path(payload)?;
        let original = snapshot(payload)?;
        // Keep the old item out of any auto-deleting temporary directory.
        let recovery = tempfile::Builder::new()
            .prefix(".filepika-recovery-")
            .tempdir_in(target.parent().unwrap())?
            .keep();
        let backup = recovery.join(target.file_name().unwrap());
        let result = (|| {
            rename_exclusive(target, &backup)?;
            let restore = |error| match rename_exclusive(&backup, target) {
                Ok(()) => error,
                Err(_) => io::Error::other(format!(
                    "Recover the previous item from {}",
                    backup.display()
                )),
            };
            if snapshot(&backup).as_ref().ok() != Some(expected) {
                return Err(restore(changed()));
            }
            if let Err(e) = rename_exclusive(payload, target) {
                return Err(restore(e));
            }
            if let Err(e) = trash(&backup) {
                if !backup.try_exists()? {
                    return Ok(());
                }
                if same_file::Handle::from_path(target).as_ref().ok() != Some(&incoming)
                    || !snapshot(target).is_ok_and(|now| {
                        now.len == original.len && now.modified == original.modified
                    })
                    || rename_exclusive(target, payload).is_err()
                {
                    return Err(io::Error::other(format!(
                        "Previous item kept at {}",
                        backup.display()
                    )));
                }
                return Err(restore(e));
            }
            Ok(())
        })();
        let _ = fs::remove_dir(recovery);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paste(source: &Path, parent: &Path, mode: Transfer) -> Step {
        Step::from(Operation::Paste {
            source: source.to_owned(),
            parent: parent.to_owned(),
            mode,
        })
    }

    #[test]
    fn keep_both_preserves_extension_and_replays_exact_path() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let dest = root.join("dest");
        fs::create_dir(&dest).unwrap();
        let source = root.join("a.tar.gz");
        fs::write(&source, "new").unwrap();
        for name in ["a.tar.gz", "a.tar (2).gz"] {
            fs::write(dest.join(name), "old").unwrap();
        }
        let mut step = paste(&source, &dest, Transfer::Copy);
        let conflict = step.conflict().unwrap().unwrap();
        let c = Control::default();
        step.resolve(&conflict, Choice::KeepBoth, &c).unwrap();
        let undo = step.run(1, &c).unwrap().unwrap();
        let copy = dest.join("a.tar (3).gz");
        assert_eq!(fs::read(&copy).unwrap(), b"new");
        let redo = undo
            .run_with_trash(1, &c, |p| fs::remove_file(p))
            .unwrap()
            .unwrap();
        assert!(!copy.exists());
        redo.run(1, &c).unwrap();
        assert_eq!(fs::read(copy).unwrap(), b"new");
        assert_eq!(fs::read(dest.join("a.tar.gz")).unwrap(), b"old");
    }

    #[test]
    fn replace_rolls_back_on_trash_error_then_replaces() {
        for mode in [Transfer::Copy, Transfer::Cut] {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path();
            let dest = root.join("dest");
            fs::create_dir(&dest).unwrap();
            let source = root.join("a");
            let target = dest.join("a");
            fs::write(&source, "new").unwrap();
            fs::write(&target, "old").unwrap();
            let mut step = paste(&source, &dest, mode);
            let conflict = step.conflict().unwrap().unwrap();
            let c = Control::default();
            step.resolve(&conflict, Choice::Replace, &c).unwrap();
            assert!(
                step.run_with_trash(1, &c, |_| Err(io::Error::other("Unavailable")))
                    .is_err()
            );
            assert_eq!(fs::read(&target).unwrap(), b"old");
            assert_eq!(fs::read(&source).unwrap(), b"new");
            let undo = step
                .run_with_trash(1, &c, |p| {
                    assert_eq!(fs::read(p)?, b"old");
                    fs::rename(p, root.join("trashed"))
                })
                .unwrap();
            undo.unwrap().verify(&target).unwrap();
            assert_eq!(fs::read(&target).unwrap(), b"new");
            assert_eq!(source.exists(), mode == Transfer::Copy);
            assert_eq!(fs::read_dir(&dest).unwrap().count(), 1);
        }
    }

    #[test]
    fn replace_refuses_stale_and_incompatible_targets() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let dest = root.join("dest");
        fs::create_dir(&dest).unwrap();
        let source = root.join("input");
        let target = dest.join("input");
        fs::write(&source, "new").unwrap();
        fs::write(&target, "old").unwrap();
        let mut step = paste(&source, &dest, Transfer::Copy);
        let conflict = step.conflict().unwrap().unwrap();
        let c = Control::default();
        step.resolve(&conflict, Choice::Replace, &c).unwrap();
        fs::write(&target, "edited later").unwrap();
        assert!(
            step.run_with_trash(1, &c, |_| panic!("unexpected trash"))
                .is_err()
        );
        assert_eq!(fs::read(&target).unwrap(), b"edited later");
        fs::remove_file(&target).unwrap();
        fs::create_dir(&target).unwrap();
        assert!(!step.conflict().unwrap().unwrap().replace_allowed);
    }

    #[test]
    fn folder_replacement_moves_whole_tree_to_trash() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let dest = root.join("dest");
        let source = root.join("folder");
        let target = dest.join("folder");
        fs::create_dir_all(&target).unwrap();
        fs::create_dir(&source).unwrap();
        fs::write(target.join("old"), "old").unwrap();
        fs::write(source.join("new"), "new").unwrap();
        let mut step = paste(&source, &dest, Transfer::Copy);
        let conflict = step.conflict().unwrap().unwrap();
        let c = Control::default();
        step.resolve(&conflict, Choice::Replace, &c).unwrap();
        step.run_with_trash(1, &c, |p| fs::rename(p, root.join("trashed")))
            .unwrap();
        assert!(root.join("trashed/old").exists());
        assert!(target.join("new").exists());
        assert!(!target.join("old").exists());
    }
}
