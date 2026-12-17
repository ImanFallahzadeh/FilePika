#[cfg(all(target_os = "linux", not(test)))]
mod x11;
use filepika_core::operations::Transfer;
use std::{io, path::PathBuf};
#[cfg(all(target_os = "linux", not(test)))]
pub use x11::{cancel, drag_out};

pub type Files = (Vec<PathBuf>, Transfer);

#[cfg(windows)]
mod win;
#[cfg(all(windows, not(test)))]
use win::Backend;
#[cfg(all(windows, not(test)))]
pub use win::drag_out;
#[cfg(all(not(windows), not(test)))]
mod unix;
#[cfg(all(not(windows), not(test)))]
use unix::Backend;

// The cached selection is a fallback only when publishing failed. Otherwise the
// current OS clipboard wins, including when another app copied plain text.
#[derive(Default)]
pub struct Bridge {
    backend: Backend,
    local_only: bool,
}
impl Bridge {
    pub fn publish(&mut self, files: &Files) -> io::Result<()> {
        let result = self.backend.write(Some(files));
        self.local_only = result.is_err();
        result
    }
    pub fn paste(&mut self, cached: &Option<Files>) -> io::Result<Option<Files>> {
        if self.local_only {
            return Ok(cached.clone());
        }
        let Some((paths, mode)) = self.backend.read()? else {
            return Ok(None);
        };
        Ok(Some((normalize(&paths)?, mode)))
    }
    pub fn reconcile(&mut self, before: &Option<Files>, after: &Option<Files>) -> io::Result<()> {
        if before.is_none() || before == after {
            return Ok(());
        }
        if self.local_only {
            self.local_only = after.is_some();
            return Ok(());
        }
        self.backend
            .replace_if_current(before.as_ref().unwrap(), after.as_ref())
    }
}

// Reject relative paths, device roots and malformed lists before dispatching
// any operation. Keep the source order and transfer nested selections once.
pub fn normalize(paths: &[PathBuf]) -> io::Result<Vec<PathBuf>> {
    use std::collections::HashSet;
    use std::path::Component;
    if paths.is_empty()
        || paths.iter().any(|p| {
            !p.is_absolute()
                || p.file_name().is_none()
                || p.components().any(|c| c == Component::ParentDir)
        })
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Expected absolute file or folder paths.",
        ));
    }
    let selected: HashSet<_> = paths.iter().map(|p| p.as_path()).collect();
    let mut seen = HashSet::new();
    Ok(paths
        .iter()
        .filter(|p| {
            seen.insert(p.as_path()) && !p.ancestors().skip(1).any(|dir| selected.contains(dir))
        })
        .cloned()
        .collect())
}

// GPUI input tests must never interact with the user's clipboard.
#[cfg(test)]
#[derive(Default)]
struct Backend {
    value: Option<Files>,
}
#[cfg(test)]
impl Backend {
    fn read(&mut self) -> io::Result<Option<Files>> {
        Ok(self.value.clone())
    }
    fn write(&mut self, value: Option<&Files>) -> io::Result<()> {
        self.value = value.cloned();
        Ok(())
    }
    fn replace_if_current(&mut self, old: &Files, new: Option<&Files>) -> io::Result<()> {
        if self.value.as_ref() == Some(old) {
            self.write(new)?
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{Bridge, Transfer, normalize};
    use std::path::PathBuf;
    #[test]
    fn clipboard_change_wins_over_cached_paths() {
        let root = std::env::temp_dir();
        let mut bridge = Bridge::default();
        let old = (vec![root.join("first")], Transfer::Cut);
        bridge.publish(&old).unwrap();
        let cached = Some(old);
        let other = (vec![root.join("second")], Transfer::Copy);
        bridge.backend.value = Some(other.clone());
        bridge.reconcile(&cached, &None).unwrap();
        assert_eq!(bridge.paste(&cached).unwrap(), Some(other));
        bridge.backend.value = None;
        assert_eq!(bridge.paste(&cached).unwrap(), None);
    }
    #[test]
    fn validates_external_paths_and_removes_covered_children() {
        let a = std::env::temp_dir().join("a");
        let b = std::env::temp_dir().join("b");
        assert!(normalize(&[PathBuf::from("relative")]).is_err());
        assert!(normalize(&[a.join("../b")]).is_err());
        assert!(normalize(&[]).is_err());
        assert_eq!(
            normalize(&[a.join("inside"), b.clone(), a.clone(), a.clone()]).unwrap(),
            [b, a]
        );
    }
}
