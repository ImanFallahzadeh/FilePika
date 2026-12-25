use std::path::PathBuf;
use windows::{
    Win32::Storage::FileSystem::{
        GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
    },
    core::PCWSTR,
};

const DRIVE_FIXED: u32 = 3;
const DRIVE_REMOTE: u32 = 4;

pub(crate) struct Drive {
    pub root: PathBuf,
    pub label: String,
    pub space: Option<(u64, u64)>,
}

fn logical_drives() -> impl Iterator<Item = (String, [u16; 4], u32)> {
    // Windows returns one bit per drive letter, starting with A.
    let mask = unsafe { GetLogicalDrives() };
    (0..26).filter_map(move |index| {
        if mask & (1 << index) == 0 {
            return None;
        }
        let letter = b'A' + index;
        let wide = [u16::from(letter), b':' as u16, b'\\' as u16, 0];
        // The null-terminated buffer lives through the call.
        let kind = unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) };
        Some((format!("{}:\\", char::from(letter)), wide, kind))
    })
}

pub(crate) fn mapped_drives() -> Vec<PathBuf> {
    logical_drives()
        .filter(|(_, _, kind)| *kind == DRIVE_REMOTE)
        .map(|(root, _, _)| PathBuf::from(root))
        .collect()
}

pub(crate) fn list() -> Vec<Drive> {
    logical_drives()
        .map(|(root, wide, kind)| {
            let mut label = String::new();
            let mut space = None;
            // Avoid reading remote shares or probing removable media for metadata.
            if kind == DRIVE_FIXED {
                let path = PCWSTR(wide.as_ptr());
                let mut name = [0u16; 261];
                let mut available = 0;
                let mut total = 0;
                // The path and writable output buffers remain valid during both calls.
                unsafe {
                    if GetVolumeInformationW(path, Some(&mut name), None, None, None, None).is_ok()
                    {
                        let end = name
                            .iter()
                            .position(|&unit| unit == 0)
                            .unwrap_or(name.len());
                        label = String::from_utf16_lossy(&name[..end]);
                    }
                    if GetDiskFreeSpaceExW(path, Some(&mut available), Some(&mut total), None)
                        .is_ok()
                        && total > 0
                    {
                        space = Some((available.min(total), total));
                    }
                }
                if label.is_empty() {
                    label = "Local Disk".into();
                }
            }
            let letter = root.trim_end_matches('\\');
            let label = if label.is_empty() {
                letter.to_owned()
            } else {
                format!("{label} ({letter})")
            };
            Drive {
                root: root.into(),
                label,
                space,
            }
        })
        .collect()
}
