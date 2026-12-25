use std::path::PathBuf;
#[cfg(windows)]
use windows::{
    Win32::Storage::FileSystem::{
        GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
    },
    core::PCWSTR,
};

#[cfg(windows)]
const DRIVE_FIXED: u32 = 3;
#[cfg(windows)]
const DRIVE_REMOTE: u32 = 4;

pub(crate) struct Drive {
    pub root: PathBuf,
    pub label: String,
    pub space: Option<(u64, u64)>,
}

#[cfg(windows)]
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

#[cfg(windows)]
pub(crate) fn search_roots() -> Vec<PathBuf> {
    logical_drives()
        .filter(|(_, _, kind)| *kind == DRIVE_FIXED)
        .map(|(root, _, _)| PathBuf::from(root))
        .collect()
}

#[cfg(unix)]
pub(crate) fn search_roots() -> Vec<PathBuf> {
    list().into_iter().map(|drive| drive.root).collect()
}

#[cfg(windows)]
pub(crate) fn mapped_drives() -> Vec<PathBuf> {
    logical_drives()
        .filter(|(_, _, kind)| *kind == DRIVE_REMOTE)
        .map(|(root, _, _)| PathBuf::from(root))
        .collect()
}

#[cfg(windows)]
pub(crate) fn list() -> Vec<Drive> {
    logical_drives()
        .map(|(root, wide, kind)| {
            let mut label = String::new();
            let mut space = None;
            // Query fixed and removable disks, avoiding network shares and optical media.
            const DRIVE_REMOVABLE: u32 = 2;
            if matches!(kind, DRIVE_FIXED | DRIVE_REMOVABLE) {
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
                    label = if kind == DRIVE_FIXED {
                        "Local Disk"
                    } else {
                        "Removable"
                    }
                    .into();
                }
            } else if kind == DRIVE_REMOTE {
                label = "Network".into();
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

#[cfg(unix)]
pub(crate) fn list() -> Vec<Drive> {
    use std::path::Path;
    let disks = sysinfo::Disks::new_with_refreshed_list();
    let mut drives = Vec::new();
    for disk in disks.list() {
        let root = disk.mount_point();
        if root != Path::new("/")
            && !disk.is_removable()
            && !["/media", "/run/media", "/mnt", "/Volumes"]
                .iter()
                .any(|prefix| root.starts_with(prefix))
        {
            continue;
        }
        let total = disk.total_space();
        drives.push(Drive {
            root: root.to_owned(),
            label: root
                .file_name()
                .map_or_else(|| "System (/)".into(), |n| n.to_string_lossy().into_owned()),
            space: (total > 0).then_some((disk.available_space().min(total), total)),
        });
    }
    drives.sort_by(|a, b| a.root.cmp(&b.root));
    drives.dedup_by(|a, b| a.root == b.root);
    drives
}
