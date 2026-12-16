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
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}

fn child(parent: &Path, name: &str) -> io::Result<PathBuf> {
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

#[cfg(windows)]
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

// Only publish the completed copy. A failed read or a name conflict drops the staging directory.
fn copy(source: &Path, parent: &Path, target: &Path) -> io::Result<()> {
    let stage = tempfile::Builder::new()
        .prefix(".filepika-")
        .tempdir_in(parent)?;
    let payload = stage.path().join("content");
    let mut pending = vec![(source.to_owned(), payload.clone())];
    while let Some((from, to)) = pending.pop() {
        if metadata(&from)?.is_dir() {
            fs::create_dir(&to)?;
            for item in fs::read_dir(from)? {
                let item = item?;
                pending.push((item.path(), to.join(item.file_name())));
            }
        } else {
            fs::copy(from, to)?;
        }
    }
    rename_exclusive(payload, target)
}

impl Operation {
    pub fn execute(&self) -> io::Result<()> {
        match self {
            Self::Create { parent, name } => fs::create_dir(child(parent, name)?),
            Self::Rename { source, name } => {
                let parent = source
                    .parent()
                    .ok_or_else(|| invalid("Cannot rename a root."))?;
                let target = child(parent, name)?;
                if target == *source {
                    return Ok(());
                }
                rename_exclusive(source, target)
            }
            Self::Paste {
                source,
                parent,
                mode,
            } => {
                let name = source
                    .file_name()
                    .ok_or_else(|| invalid("Choose a file or folder."))?;
                let mut target = parent.join(name);
                check_destination(source, parent)?;
                if let Some(dir) = source.parent()
                    && same_file::is_same_file(dir, parent)?
                {
                    if *mode == Transfer::Cut {
                        return Err(invalid("Already in this folder."));
                    }
                    let mut duplicate = std::ffi::OsString::from("Copy of ");
                    duplicate.push(name);
                    target = parent.join(duplicate);
                }
                if target.try_exists()? {
                    return Err(io::Error::new(
                        io::ErrorKind::AlreadyExists,
                        "The destination name is already taken.",
                    ));
                }
                match mode {
                    Transfer::Copy => copy(source, parent, &target),
                    Transfer::Cut => rename_exclusive(source, target),
                }
            }
            Self::Trash(path) => {
                if path.file_name().is_none() {
                    return Err(invalid("Cannot trash a root."));
                }
                trash::delete(path).map_err(io::Error::other)
            }
        }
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
