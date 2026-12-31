pub mod analysis;
pub mod archive;
pub mod automation;
pub mod cleanup;
pub mod conflict;
pub mod encryption;
pub mod network;
mod pacing;
pub mod parts;
pub mod plugins;
pub mod sync;
pub mod vault;
use renamore::rename_exclusive;
use std::{
    fs, io,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transfer {
    Copy,
    Cut,
}

#[derive(Debug, Clone)]
pub enum Operation {
    Create {
        parent: PathBuf,
        name: String,
    },
    Rename {
        source: PathBuf,
        name: String,
    },
    Paste {
        source: PathBuf,
        parent: PathBuf,
        mode: Transfer,
    },
    Trash(PathBuf),
    RemoveEmpty(PathBuf),
    Relocate {
        source: PathBuf,
        target: PathBuf,
    },
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

pub fn rename_target(source: &Path, name: &str) -> io::Result<PathBuf> {
    child(
        source
            .parent()
            .ok_or_else(|| invalid("Cannot rename a root."))?,
        name,
    )
}

pub fn child(parent: &Path, name: &str) -> io::Result<PathBuf> {
    if name.trim().is_empty()
        || matches!(name, "." | "..")
        || name.contains(['/', '\\', '\0'])
        || Path::new(name).file_name() != Some(name.as_ref())
    {
        return Err(invalid("Enter a single file or folder name."));
    }
    #[cfg(windows)]
    if name.ends_with([' ', '.'])
        || name.contains([':', '*', '?', '"', '<', '>', '|'])
        || name.chars().any(char::is_control)
        || reserved_device(name)
    {
        return Err(invalid("This name is not valid on Windows."));
    }
    Ok(parent.join(name))
}

fn reserved_device(name: &str) -> bool {
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "CON" | "NUL" | "PRN" | "AUX" | "CONIN$" | "CONOUT$"
    ) || matches!(
        stem.strip_prefix("COM")
            .or_else(|| stem.strip_prefix("LPT")),
        Some("1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³")
    )
}

fn metadata(path: &Path) -> io::Result<fs::Metadata> {
    let meta = fs::symlink_metadata(path)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return Err(invalid("Reparse points are not supported."));
        }
    }
    if !meta.is_file() && !meta.is_dir() {
        return Err(invalid("Links and special files are not supported."));
    }
    Ok(meta)
}

fn check_destination(source: &Path, parent: &Path) -> io::Result<()> {
    if metadata(source)?.is_dir() {
        let source_id = same_file::Handle::from_path(source)?;
        for ancestor in parent.canonicalize()?.ancestors() {
            if same_file::Handle::from_path(ancestor)? == source_id {
                return Err(invalid("A folder cannot be placed inside itself."));
            }
        }
    }
    Ok(())
}

use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Default, Clone)]
pub struct Progress {
    pub item: usize,
    pub name: String,
    pub bytes: u64,
    pub size: u64,
}

#[derive(Default)]
pub struct Control {
    gate: pacing::Gate,
    cancelled: AtomicBool,
    progress: Mutex<Progress>,
    #[cfg(test)]
    cancel_after: Option<u64>,
}

impl Control {
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
        self.gate.wake();
    }
    pub fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }
    pub fn snapshot(&self) -> Progress {
        self.progress.lock().unwrap().clone()
    }
    fn check(&self) -> io::Result<()> {
        self.wait_for(0)
    }
    fn interrupted(&self) -> io::Result<()> {
        if self.cancelled() {
            Err(io::Error::new(io::ErrorKind::Interrupted, "Cancelled"))
        } else {
            Ok(())
        }
    }
    fn file(&self, path: &Path) {
        let mut p = self.progress.lock().unwrap();
        p.name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
    }
}

fn transfer_size(source: &Path, c: &Control) -> io::Result<u64> {
    let mut pending = vec![source.to_owned()];
    let mut total = 0u64;
    while let Some(path) = pending.pop() {
        c.check()?;
        let meta = metadata(&path)?;
        if meta.is_dir() {
            for item in fs::read_dir(path)? {
                c.check()?;
                pending.push(item?.path());
            }
        } else {
            total = total.saturating_add(meta.len());
        }
    }
    Ok(total)
}

// The same deterministic walk fingerprints staged copies and checks them before undo.
// Frame names and lengths so different tree layouts cannot hash to the same byte stream.
fn walk(source: &Path, dest: Option<&Path>, control: &Control) -> io::Result<[u8; 32]> {
    control.file(source);
    let size = transfer_size(source, control)?;
    control.progress.lock().unwrap().size = size;
    let mut hash = Sha256::new();
    let mut buf = vec![0; 512 * 1024];
    let mut pending = vec![PathBuf::new()];
    while let Some(relative) = pending.pop() {
        control.check()?;
        let from = if relative.as_os_str().is_empty() {
            source.to_owned()
        } else {
            source.join(&relative)
        };
        let to = dest.map(|d| {
            if relative.as_os_str().is_empty() {
                d.to_owned()
            } else {
                d.join(&relative)
            }
        });
        let meta = metadata(&from)?;
        let name = relative.as_os_str().as_encoded_bytes();
        hash.update(name.len().to_le_bytes());
        hash.update(name);
        hash.update([meta.is_dir() as u8]);
        if meta.is_dir() {
            if let Some(to) = to {
                fs::create_dir(to)?;
            }
            let start = pending.len();
            for item in fs::read_dir(from)? {
                control.check()?;
                pending.push(relative.join(item?.file_name()));
            }
            pending[start..].sort_unstable();
        } else {
            control.file(&from);
            hash.update(meta.len().to_le_bytes());
            let mut input = fs::File::open(&from)?;
            let mut output = to.map(fs::File::create_new).transpose()?;
            let mut bytes = 0;
            loop {
                control.check()?;
                let chunk = control.chunk_size(buf.len());
                let n = input.read(&mut buf[..chunk])?;
                if n == 0 {
                    break;
                }
                if let Some(out) = &mut output {
                    control.wait_for(n)?;
                    out.write_all(&buf[..n])?;
                }
                hash.update(&buf[..n]);
                bytes += n as u64;
                let mut p = control.progress.lock().unwrap();
                p.bytes = p.bytes.saturating_add(n as u64);
                #[cfg(test)]
                if control.cancel_after.is_some_and(|limit| p.bytes >= limit) {
                    control.cancel();
                }
            }
            if bytes != meta.len() {
                return Err(invalid("File changed during transfer."));
            }
            if let Some(out) = output {
                out.set_permissions(meta.permissions())?;
            }
        }
    }
    Ok(hash.finalize().into())
}

#[derive(Debug, PartialEq, Clone)]
struct Identity {
    #[cfg(unix)]
    inode: (u64, u64),
    created: Option<std::time::SystemTime>,
    directory: bool,
}
fn identity(path: &Path) -> io::Result<Identity> {
    let m = fs::symlink_metadata(path)?;
    #[cfg(unix)]
    use std::os::unix::fs::MetadataExt;
    Ok(Identity {
        #[cfg(unix)]
        inode: (m.dev(), m.ino()),
        created: m.created().ok(),
        directory: m.is_dir(),
    })
}

// Only successful steps yield an inverse. Never permanently delete copied data.
#[derive(Debug)]
pub struct Step {
    op: Operation,
    guard: Option<Identity>,
    watched: Option<automation::Stamp>,
    fingerprint: Option<[u8; 32]>,
    replay: Option<Operation>,
    replace: Option<conflict::Snapshot>,
    alternate: Option<PathBuf>,
}
impl From<Operation> for Step {
    fn from(op: Operation) -> Self {
        Self {
            op,
            guard: None,
            watched: None,
            fingerprint: None,
            replay: None,
            replace: None,
            alternate: None,
        }
    }
}
impl Step {
    // Reject occupied destinations before changing any item. The exclusive
    // move still protects against targets appearing after this check.
    pub fn preflight_renames(steps: &[Self], control: &Control) -> io::Result<()> {
        if steps.len() < 2 {
            return Ok(());
        }
        for step in steps {
            let Operation::Rename { source, name } = step.operation() else {
                continue;
            };
            control.check()?;
            fs::symlink_metadata(source)?;
            let target = rename_target(source, name)?;
            if target != *source {
                match fs::symlink_metadata(target) {
                    Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                    Err(e) => return Err(e),
                    Ok(_) => return Err(io::ErrorKind::AlreadyExists.into()),
                }
            }
        }
        Ok(())
    }

    pub fn operation(&self) -> &Operation {
        &self.op
    }
    // Redo of a create or copy produces a fresh filesystem identity. Later moves
    // recorded against that output must follow the newly created object.
    pub fn rebind_output(&mut self, inverse: &Step) -> bool {
        if let Operation::Relocate { source, .. } = &self.op
            && let Operation::RemoveEmpty(path)
            | Operation::Trash(path)
            | Operation::Relocate { source: path, .. } = &inverse.op
            && source == path
        {
            self.guard = inverse.guard.clone();
            return true;
        }
        false
    }
    fn verify(&self, path: &Path) -> io::Result<()> {
        if let Some(expected) = &self.guard
            && identity(path)? != *expected
        {
            return Err(invalid("Item was replaced. Operation stopped."));
        }
        Ok(())
    }
    fn move_to(&self, source: &Path, target: PathBuf, c: &Control) -> io::Result<Option<Self>> {
        self.verify(source)?;
        let guard = identity(source)?;
        c.check()?;
        rename_exclusive(source, &target)?;
        let mut inverse = Step::from(Operation::Relocate {
            source: target,
            target: source.to_owned(),
        });
        inverse.guard = Some(guard);
        Ok(Some(inverse))
    }
    pub fn run(&self, index: usize, c: &Control) -> io::Result<Option<Self>> {
        self.run_with_trash(index, c, |path| {
            trash::delete(path).map_err(io::Error::other)
        })
    }

    fn run_with_trash(
        &self,
        index: usize,
        c: &Control,
        send_to_trash: impl FnOnce(&Path) -> io::Result<()>,
    ) -> io::Result<Option<Self>> {
        *c.progress.lock().unwrap() = Progress {
            item: index,
            ..Default::default()
        };
        c.check()?;
        match &self.op {
            Operation::Create { parent, name } => {
                let path = child(parent, name)?;
                fs::create_dir(&path)?;
                let Ok(guard) = identity(&path) else {
                    return Ok(None);
                };
                let mut inverse = Step::from(Operation::RemoveEmpty(path));
                inverse.guard = Some(guard);
                inverse.replay = Some(self.op.clone());
                Ok(Some(inverse))
            }
            Operation::RemoveEmpty(path) => {
                self.verify(path)?;
                fs::remove_dir(path)?;
                Ok(self.replay.clone().map(Self::from))
            }
            Operation::Rename { source, name } => {
                let target = rename_target(source, name)?;
                if target == *source {
                    return Ok(None);
                }
                self.move_to(source, target, c)
            }
            Operation::Relocate { source, target } => self.move_to(source, target.clone(), c),
            Operation::Paste {
                source,
                parent,
                mode,
            } => {
                if let Some(stamp) = &self.watched
                    && &automation::Stamp::read(source)? != stamp
                {
                    return Err(invalid("Rule source changed. Preview again."));
                }
                let default = self.paste_target(source, parent, *mode)?;
                let target = self.alternate.clone().unwrap_or(default);
                if self.replace.is_none() && target.try_exists()? {
                    return Err(io::ErrorKind::AlreadyExists.into());
                }
                if *mode == Transfer::Cut {
                    let guard = identity(source)?;
                    c.check()?;
                    self.publish(source, &target, send_to_trash)?;
                    let guard = identity(&target).unwrap_or(guard);
                    let mut inverse = Step::from(Operation::Relocate {
                        source: target,
                        target: source.clone(),
                    });
                    inverse.guard = Some(guard);
                    return Ok(Some(inverse));
                }
                let stage = tempfile::Builder::new()
                    .prefix(".filepika-")
                    .tempdir_in(parent)?;
                let payload = stage.path().join("content");
                let digest = walk(source, Some(&payload), c)?;
                if self.fingerprint.is_some_and(|expected| expected != digest) {
                    return Err(invalid("Source changed. Copy stopped."));
                }
                let guard = identity(&payload)?;
                c.check()?;
                self.publish(&payload, &target, send_to_trash)?;
                let guard = identity(&target).unwrap_or(guard);
                let mut inverse = Self::from(Operation::Trash(target));
                inverse.guard = Some(guard);
                inverse.fingerprint = Some(digest);
                inverse.alternate = self.alternate.clone();
                inverse.replay = Some(self.op.clone());
                Ok(Some(inverse))
            }
            Operation::Trash(path) => {
                if path.file_name().is_none() {
                    return Err(invalid("Cannot trash a root."));
                }
                self.verify(path)?;
                if let Some(expected) = self.fingerprint
                    && walk(path, None, c)? != expected
                {
                    return Err(invalid("Copy was edited. Undo stopped."));
                }
                c.check()?;
                self.verify(path)?;
                send_to_trash(path)?;
                Ok(self.replay.clone().map(|op| Self {
                    fingerprint: self.fingerprint,
                    alternate: self.alternate.clone(),
                    ..Self::from(op)
                }))
            }
        }
    }
}
impl Operation {
    pub fn execute(&self) -> io::Result<()> {
        Step::from(self.clone())
            .run(1, &Control::default())
            .map(|_| ())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    #[test]
    fn rejects_windows_device_names() {
        for name in ["con.txt", "NUL", "LPT1.bin", "COM2", "AUX ", "doc:stream"] {
            assert!(child(Path::new("."), name).is_err());
        }
        assert!(child(Path::new("."), "comments.txt").is_ok());
    }
    #[test]
    fn create_rename_and_conflicts() {
        let tmp = tempfile::tempdir().unwrap();
        let parent = tmp.path().to_owned();
        for name in ["", ".", "..", "../escape", "foo/bar", "a\\b", "/absolute"] {
            assert!(
                Operation::Create {
                    parent: parent.clone(),
                    name: name.into()
                }
                .execute()
                .is_err()
            );
        }
        Operation::Create {
            parent: parent.clone(),
            name: "notes".into(),
        }
        .execute()
        .unwrap();
        let source = parent.join("notes");
        Operation::Rename {
            source,
            name: "work".into(),
        }
        .execute()
        .unwrap();
        assert!(parent.join("work").is_dir());
        let source = parent.join("first");
        fs::write(&source, "one").unwrap();
        fs::write(parent.join("second"), "two").unwrap();
        assert!(
            Operation::Rename {
                source: source.clone(),
                name: "second".into()
            }
            .execute()
            .is_err()
        );
        assert_eq!(fs::read_to_string(source).unwrap(), "one");
        assert_eq!(fs::read_to_string(parent.join("second")).unwrap(), "two");
    }
    #[test]
    fn undo_and_redo_copy_verify_both_sides() {
        let tmp = tempfile::tempdir().unwrap();
        let parent = tmp.path().to_owned();
        let source = parent.join("folder");
        fs::create_dir(&source).unwrap();
        fs::write(source.join("data"), "original").unwrap();
        let op = Step::from(Operation::Paste {
            source: source.clone(),
            parent: parent.clone(),
            mode: Transfer::Copy,
        });
        let undo = op.run(1, &Control::default()).unwrap().unwrap();
        let copy = parent.join("Copy of folder");
        let redo = undo
            .run_with_trash(1, &Control::default(), |path| {
                fs::rename(path, parent.join("mock-trash"))
            })
            .unwrap()
            .unwrap();
        assert!(!copy.exists());
        fs::write(source.join("data"), "changed").unwrap();
        assert!(redo.run(1, &Control::default()).is_err());
        assert!(!copy.exists());
        fs::write(source.join("data"), "original").unwrap();
        redo.run(1, &Control::default()).unwrap().unwrap();
        assert_eq!(fs::read_to_string(copy.join("data")).unwrap(), "original");
    }

    #[test]
    fn cancellation_discards_stage_and_reports_bytes() {
        let tmp = tempfile::tempdir().unwrap();
        let source = tmp.path().join("src");
        let parent = tmp.path().join("out");
        fs::create_dir(&source).unwrap();
        fs::create_dir(&parent).unwrap();
        fs::write(source.join("a"), vec![7; 1024 * 1024]).unwrap();
        fs::write(source.join("b"), vec![8; 1024 * 1024]).unwrap();
        let step = Step::from(Operation::Paste {
            source: source.clone(),
            parent: parent.clone(),
            mode: Transfer::Copy,
        });
        let c = Control {
            cancel_after: Some(1),
            ..Default::default()
        };
        assert_eq!(
            step.run(2, &c).unwrap_err().kind(),
            io::ErrorKind::Interrupted
        );
        let p = c.snapshot();
        assert_eq!((p.item, p.size, p.bytes), (2, 2097152, 524288));
        assert_eq!(fs::read_dir(&parent).unwrap().count(), 0);
        assert_eq!(fs::metadata(source.join("a")).unwrap().len(), 1048576);
    }

    #[test]
    fn undo_rejects_edited_duplicate_and_nonempty_creation() {
        let tmp = tempfile::tempdir().unwrap();
        let parent = tmp.path().to_owned();
        let source = parent.join("note");
        fs::write(&source, "abc").unwrap();
        let undo = Step::from(Operation::Paste {
            source,
            parent: parent.clone(),
            mode: Transfer::Copy,
        })
        .run(1, &Control::default())
        .unwrap()
        .unwrap();
        let copy = parent.join("Copy of note");
        fs::write(&copy, "xyz").unwrap();
        assert!(undo.run(1, &Control::default()).is_err());
        assert_eq!(fs::read_to_string(copy).unwrap(), "xyz");
        let undo = Step::from(Operation::Create {
            parent: parent.clone(),
            name: "folder".into(),
        })
        .run(1, &Control::default())
        .unwrap()
        .unwrap();
        fs::write(parent.join("folder/added"), "keep").unwrap();
        assert!(undo.run(1, &Control::default()).is_err());
        assert!(parent.join("folder/added").exists());
    }

    #[test]
    fn nested_copy_cut_and_self_copy() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        let out = tmp.path().join("out");
        fs::create_dir_all(src.join("nested")).unwrap();
        fs::create_dir(&out).unwrap();
        fs::write(src.join("nested/a"), "data").unwrap();
        let paste = |parent: &Path, mode| {
            Operation::Paste {
                source: src.clone(),
                parent: parent.to_owned(),
                mode,
            }
            .execute()
        };
        assert!(paste(&src.join("nested"), Transfer::Copy).is_err());
        assert!(paste(&src, Transfer::Cut).is_err());
        paste(&out, Transfer::Copy).unwrap();
        assert_eq!(
            fs::read_to_string(out.join("src/nested/a")).unwrap(),
            "data"
        );
        assert!(paste(&out, Transfer::Cut).is_err());
        assert!(src.exists());
        paste(tmp.path(), Transfer::Copy).unwrap();
        assert!(tmp.path().join("Copy of src/nested/a").is_file());
        let new = tmp.path().join("new");
        fs::create_dir(&new).unwrap();
        paste(&new, Transfer::Cut).unwrap();
        assert!(!src.exists());
        assert!(new.join("src/nested/a").exists());
    }
}
