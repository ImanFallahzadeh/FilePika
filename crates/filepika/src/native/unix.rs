use super::*;
use arboard::{Clipboard, Error};

// On X11 the clipboard owner must stay alive so that other apps can request
// text/uri-list. On macOS arboard uses native file URLs on NSPasteboard.
#[derive(Default)]
pub(super) struct Backend {
    clipboard: Option<Clipboard>,
    cut: Option<Vec<PathBuf>>,
}
impl Backend {
    fn get(&mut self) -> io::Result<&mut Clipboard> {
        if self.clipboard.is_none() {
            self.clipboard = Some(Clipboard::new().map_err(io::Error::other)?);
        }
        Ok(self.clipboard.as_mut().unwrap())
    }
    pub fn read(&mut self) -> io::Result<Option<Files>> {
        let paths = match self.get()?.get().file_list() {
            Ok(p) if !p.is_empty() => p,
            Ok(_) | Err(Error::ContentNotAvailable) => {
                self.cut = None;
                return Ok(None);
            }
            Err(e) => return Err(io::Error::other(e)),
        };
        let mode = if self.cut.as_ref() == Some(&paths) {
            Transfer::Cut
        } else {
            self.cut = None;
            Transfer::Copy
        };
        Ok(Some((paths, mode)))
    }
    pub fn write(&mut self, value: Option<&Files>) -> io::Result<()> {
        if let Some((paths, mode)) = value {
            self.get()?
                .set()
                .file_list(paths)
                .map_err(io::Error::other)?;
            self.cut = (*mode == Transfer::Cut).then(|| paths.clone());
        } else {
            self.get()?.clear().map_err(io::Error::other)?;
            self.cut = None;
        }
        Ok(())
    }
    pub fn replace_if_current(&mut self, old: &Files, new: Option<&Files>) -> io::Result<()> {
        if self.read()?.as_ref() == Some(old) {
            self.write(new)?;
        }
        Ok(())
    }
}
