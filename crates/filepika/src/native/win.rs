use super::*;
use std::os::windows::ffi::OsStrExt;
#[cfg(not(test))]
use std::os::windows::ffi::OsStringExt;

// DROPFILES has a fixed 20-byte header. Its payload is a double-NUL-terminated
// list of UTF-16 paths, including names that cannot round-trip through UTF-8.
fn file_list(paths: &[PathBuf]) -> Vec<u8> {
    let mut data = Vec::new();
    for field in [20u32, 0, 0, 0, 1] {
        data.extend(field.to_le_bytes());
    }
    for path in paths {
        for unit in path.as_os_str().encode_wide().chain([0]) {
            data.extend(unit.to_le_bytes());
        }
    }
    data.extend([0, 0]);
    data
}

#[cfg(not(test))]
pub use platform::{Backend, drag_out};

#[cfg(not(test))]
mod platform {
    use super::*;
    use windows::{
        Win32::{
            Foundation::{GlobalFree, HANDLE, HGLOBAL},
            System::{
                DataExchange::*,
                Memory::*,
                Ole::{CF_HDROP, DROPEFFECT_COPY, DROPEFFECT_MOVE, OleInitialize},
            },
            UI::{
                Input::KeyboardAndMouse::{
                    GetActiveWindow, GetAsyncKeyState, ReleaseCapture, VK_LBUTTON,
                },
                Shell::{DragQueryFileW, HDROP, SHDoDragDrop},
            },
        },
        core::w,
    };

    const FILES: u32 = CF_HDROP.0 as u32;
    fn effect_format() -> u32 {
        unsafe { RegisterClipboardFormatW(w!("Preferred DropEffect")) }
    }

    struct Open;
    impl Drop for Open {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseClipboard();
            }
        }
    }
    impl Open {
        fn acquire() -> io::Result<Self> {
            // Called from the GPUI event thread. A real owner is required after EmptyClipboard.
            unsafe {
                let owner = GetActiveWindow();
                if owner.is_invalid() {
                    return Err(io::Error::other("No active clipboard owner"));
                }
                OpenClipboard(Some(owner))?;
            }
            Ok(Self)
        }
        fn read(&self) -> io::Result<Option<Files>> {
            // Clipboard handles remain owned by Windows and valid only until CloseClipboard.
            unsafe {
                if IsClipboardFormatAvailable(FILES).is_err() {
                    return Ok(None);
                }
                let data = GetClipboardData(FILES)?;
                let drop = HDROP(data.0);
                let count = DragQueryFileW(drop, u32::MAX, None);
                let mut paths = Vec::new();
                for i in 0..count {
                    let len = DragQueryFileW(drop, i, None);
                    if len == 0 || len > 32767 {
                        return Err(io::Error::other("Invalid clipboard file name"));
                    }
                    let mut buf = vec![0; len as usize + 1];
                    if DragQueryFileW(drop, i, Some(&mut buf)) != len {
                        return Err(io::Error::other("Incomplete clipboard file name"));
                    }
                    paths.push(PathBuf::from(std::ffi::OsString::from_wide(
                        &buf[..len as usize],
                    )));
                }
                let mut mode = Transfer::Copy;
                let format = effect_format();
                if format != 0
                    && let Ok(handle) = GetClipboardData(format)
                {
                    let mem = HGLOBAL(handle.0);
                    if GlobalSize(mem) >= 4 {
                        let ptr = GlobalLock(mem);
                        if !ptr.is_null() {
                            let effect = ptr.cast::<u32>().read_unaligned();
                            let _ = GlobalUnlock(mem);
                            if effect == DROPEFFECT_MOVE.0 {
                                mode = Transfer::Cut;
                            }
                        }
                    }
                }
                Ok(Some((paths, mode)))
            }
        }
        fn write(&self, files: Option<&Files>) -> io::Result<()> {
            let Some((paths, mode)) = files else {
                unsafe { EmptyClipboard()? };
                return Ok(());
            };
            let format = effect_format();
            if format == 0 {
                return Err(io::Error::last_os_error());
            }
            let effect = if *mode == Transfer::Cut {
                DROPEFFECT_MOVE
            } else {
                DROPEFFECT_COPY
            };
            let names = Block::new(&file_list(paths))?;
            let flag = Block::new(&effect.0.to_le_bytes())?;
            unsafe {
                EmptyClipboard()?;
            }
            names.publish(FILES)?;
            flag.publish(format)
        }
    }

    // Ownership of a movable block transfers to Windows only on successful SetClipboardData.
    struct Block(HGLOBAL);
    impl Block {
        fn new(bytes: &[u8]) -> io::Result<Self> {
            unsafe {
                let block = Self(GlobalAlloc(GMEM_MOVEABLE, bytes.len())?);
                let ptr = GlobalLock(block.0);
                if ptr.is_null() {
                    return Err(io::Error::last_os_error());
                }
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr.cast(), bytes.len());
                let _ = GlobalUnlock(block.0);
                Ok(block)
            }
        }
        fn publish(self, format: u32) -> io::Result<()> {
            unsafe {
                SetClipboardData(format, Some(HANDLE(self.0.0)))?;
            }
            std::mem::forget(self);
            Ok(())
        }
    }
    impl Drop for Block {
        fn drop(&mut self) {
            unsafe {
                let _ = GlobalFree(Some(self.0));
            }
        }
    }

    #[derive(Default)]
    pub struct Backend {
        sequence: u32,
    }
    impl Backend {
        pub fn read(&mut self) -> io::Result<Option<Files>> {
            let clipboard = Open::acquire()?;
            let value = clipboard.read()?;
            self.sequence = unsafe { GetClipboardSequenceNumber() };
            Ok(value)
        }
        pub fn write(&mut self, value: Option<&Files>) -> io::Result<()> {
            let clipboard = Open::acquire()?;
            clipboard.write(value)?;
            self.sequence = unsafe { GetClipboardSequenceNumber() };
            Ok(())
        }
        pub fn replace_if_current(&mut self, old: &Files, new: Option<&Files>) -> io::Result<()> {
            let clipboard = Open::acquire()?;
            if self.sequence == unsafe { GetClipboardSequenceNumber() }
                && clipboard.read()?.as_ref() == Some(old)
            {
                clipboard.write(new)?;
                self.sequence = unsafe { GetClipboardSequenceNumber() };
            }
            Ok(())
        }
    }

    pub fn drag_out(paths: Vec<PathBuf>) -> io::Result<()> {
        // GPUI captured the mouse on button down. Hand it off before entering the
        // shell's modal OLE loop on its own STA, avoiding reentrant GPUI callbacks.
        unsafe {
            ReleaseCapture()?;
        }
        std::thread::Builder::new()
            .name("FilePika drag".into())
            .spawn(move || {
                if let Err(e) = shell_drag(paths) {
                    eprintln!("Shell drag failed: {e}");
                }
            })?;
        Ok(())
    }

    fn shell_drag(paths: Vec<PathBuf>) -> io::Result<()> {
        unsafe {
            OleInitialize(None)?;
            let _apartment = Apartment;
            let data = drag_data(paths)?;
            if GetAsyncKeyState(VK_LBUTTON.0 as i32) < 0 {
                SHDoDragDrop(None, &data, None, DROPEFFECT_COPY)?;
            }
            Ok(())
        }
    }
}

use windows::{
    Win32::{
        System::{Com::IDataObject, Ole::OleUninitialize},
        UI::Shell::{
            BHID_DataObject, Common::ITEMIDLIST, ILCreateFromPathW, ILFree,
            SHCreateShellItemArrayFromIDLists,
        },
    },
    core::PCWSTR,
};
struct Pidls(Vec<*const ITEMIDLIST>);
impl Drop for Pidls {
    fn drop(&mut self) {
        for &p in &self.0 {
            unsafe { ILFree(Some(p)) }
        }
    }
}
struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { OleUninitialize() }
    }
}

fn drag_data(paths: Vec<PathBuf>) -> io::Result<IDataObject> {
    unsafe {
        let mut ids = Pidls(Vec::new());
        for path in paths {
            let wide: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
            let id = ILCreateFromPathW(PCWSTR(wide.as_ptr()));
            if id.is_null() {
                return Err(io::Error::other("Could not prepare file for drag"));
            }
            ids.0.push(id);
        }
        let items = SHCreateShellItemArrayFromIDLists(&ids.0)?;
        let data: IDataObject = items.BindToHandler(None, &BHID_DataObject)?;

        Ok(data)
    }
}
#[cfg(test)]
mod tests {
    use super::file_list;
    use std::{ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf};
    use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};

    #[test]
    fn shell_drag_offers_real_files_without_touching_clipboard() {
        use windows::Win32::System::{
            Com::{DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL},
            Ole::{CF_HDROP, OleInitialize, ReleaseStgMedium},
        };
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("file with spaces.txt");
        std::fs::write(&file, "payload").unwrap();
        let sub = tmp.path().join("folder");
        std::fs::create_dir(&sub).unwrap();
        unsafe {
            OleInitialize(None).unwrap();
            let _apartment = super::Apartment;
            let data = super::drag_data(vec![file, sub]).unwrap();
            let format = FORMATETC {
                cfFormat: CF_HDROP.0,
                ptd: std::ptr::null_mut(),
                dwAspect: DVASPECT_CONTENT.0,
                lindex: -1,
                tymed: TYMED_HGLOBAL.0 as _,
            };
            let mut medium = data.GetData(&format).unwrap();
            let count = DragQueryFileW(HDROP(medium.u.hGlobal.0), u32::MAX, None);
            ReleaseStgMedium(&mut medium);
            assert_eq!(count, 2);
        }
    }
    #[test]
    fn windows_shell_decodes_unicode_file_list() {
        let files = [
            PathBuf::from(r"C:\a folder\the cat.txt"),
            PathBuf::from(r"D:\資料\🦀.png"),
        ];
        use windows::Win32::{
            Foundation::GlobalFree,
            System::Memory::{GMEM_FIXED, GlobalAlloc},
        };
        let payload = file_list(&files);
        unsafe {
            let data = GlobalAlloc(GMEM_FIXED, payload.len()).unwrap();
            std::ptr::copy_nonoverlapping(payload.as_ptr(), data.0.cast(), payload.len());
            let handle = HDROP(data.0);
            assert_eq!(DragQueryFileW(handle, u32::MAX, None), 2);
            for (i, file) in files.iter().enumerate() {
                let mut buf = [0u16; 256];
                let len = DragQueryFileW(handle, i as u32, Some(&mut buf));
                assert_eq!(OsString::from_wide(&buf[..len as usize]), file.as_os_str());
            }
            let _ = GlobalFree(Some(data));
        }
    }
}
