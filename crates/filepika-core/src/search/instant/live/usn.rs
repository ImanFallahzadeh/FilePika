use super::Changes;
use std::{
    ffi::OsString,
    fs::File,
    io,
    mem::{size_of, size_of_val},
    os::windows::{
        ffi::OsStringExt,
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle},
    },
    path::{Component, Path, PathBuf, Prefix},
    ptr,
};
use windows_sys::Win32::{
    Foundation::INVALID_HANDLE_VALUE,
    Storage::FileSystem::*,
    System::{IO::DeviceIoControl, Ioctl::*},
};

pub(super) struct Journal {
    volume: File,
    root: PathBuf,
    request: READ_USN_JOURNAL_DATA_V1,
    buffer: Vec<u8>,
}

impl Journal {
    pub(super) fn open(root: &Path) -> io::Result<Self> {
        let Some(Component::Prefix(prefix)) = root.components().next() else {
            return Err(io::ErrorKind::Unsupported.into());
        };
        let (Prefix::Disk(letter) | Prefix::VerbatimDisk(letter)) = prefix.kind() else {
            return Err(io::ErrorKind::Unsupported.into());
        };
        let volume = File::options()
            .access_mode(FILE_READ_ATTRIBUTES)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .open(format!(r"{}:\", letter as char))?;
        let mut info = USN_JOURNAL_DATA_V0::default();
        let mut bytes = 0;
        // Both requests are synchronous and the output buffer lives through the call.
        let ok = unsafe {
            DeviceIoControl(
                volume.as_raw_handle(),
                FSCTL_QUERY_USN_JOURNAL,
                ptr::null(),
                0,
                ptr::from_mut(&mut info).cast(),
                size_of_val(&info) as u32,
                &mut bytes,
                ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        if bytes < size_of_val(&info) as u32 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(Self {
            volume,
            root: root.to_owned(),
            buffer: vec![0; 65536],
            request: READ_USN_JOURNAL_DATA_V1 {
                StartUsn: info.NextUsn,
                UsnJournalID: info.UsnJournalID,
                MinMajorVersion: 2,
                MaxMajorVersion: 2,
                ReasonMask: USN_REASON_FILE_CREATE
                    | USN_REASON_FILE_DELETE
                    | USN_REASON_RENAME_OLD_NAME
                    | USN_REASON_RENAME_NEW_NAME
                    | USN_REASON_DATA_EXTEND
                    | USN_REASON_DATA_TRUNCATION
                    | USN_REASON_DATA_OVERWRITE
                    | USN_REASON_BASIC_INFO_CHANGE,
                ..Default::default()
            },
        })
    }

    // Directory notifications stay active across journal wraps, permission
    // failures and volumes without a journal. Never create or change a journal.
    pub(super) fn poll(&mut self, batch: &mut Changes, file: &Path) -> io::Result<()> {
        let mut bytes = 0;
        // Input and output point at distinct initialized buffers of the specified sizes.
        let ok = unsafe {
            DeviceIoControl(
                self.volume.as_raw_handle(),
                FSCTL_READ_UNPRIVILEGED_USN_JOURNAL,
                ptr::from_ref(&self.request).cast(),
                size_of_val(&self.request) as u32,
                self.buffer.as_mut_ptr().cast(),
                self.buffer.len() as u32,
                &mut bytes,
                ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        if bytes < 8 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut records = &self.buffer[8..bytes as usize];
        let mut previous = None;
        while !records.is_empty() {
            let (len, parent, name, subtree) = parse(records)?;
            records = &records[len..];
            // The unprivileged reader can omit names. Resolve an existing
            // entry by its own ID, leaving deleted names to directory events.
            if name.is_empty() {
                if let Some(path) = resolve_id(&self.volume, parent)
                    && path.starts_with(&self.root)
                    && !file.parent().is_some_and(|cache| path.starts_with(cache))
                {
                    batch.push(path, subtree);
                }
                continue;
            }
            if !matches!(&previous,Some((id,_)) if *id==parent) {
                previous = Some((parent, resolve_id(&self.volume, parent)));
            }
            if let Some((_, Some(dir))) = &previous
                && !file.parent().is_some_and(|cache| dir.starts_with(cache))
            {
                let path = dir.join(name);
                if path.starts_with(&self.root) {
                    batch.push(path, subtree);
                }
            }
        }
        self.request.StartUsn = i64::from_le_bytes(self.buffer[..8].try_into().unwrap());
        Ok(())
    }
}

fn resolve_id(volume: &File, id: u64) -> Option<PathBuf> {
    let descriptor = FILE_ID_DESCRIPTOR {
        dwSize: size_of::<FILE_ID_DESCRIPTOR>() as u32,
        Type: FileIdType,
        Anonymous: FILE_ID_DESCRIPTOR_0 { FileId: id as i64 },
    };
    // The descriptor is a V2 NTFS reference. File owns the returned handle.
    let handle = unsafe {
        OpenFileById(
            volume.as_raw_handle(),
            &descriptor,
            FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            ptr::null(),
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return None;
    }
    let dir = unsafe { File::from_raw_handle(handle) };
    let mut buf = [0u16; 1024];
    let n = unsafe {
        GetFinalPathNameByHandleW(dir.as_raw_handle(), buf.as_mut_ptr(), buf.len() as u32, 0)
    } as usize;
    if n == 0 || n >= buf.len() {
        return None;
    }
    let raw = String::from_utf16(&buf[..n]).ok()?;
    Some(PathBuf::from(raw.strip_prefix(r"\\?\")?))
}

fn parse(record: &[u8]) -> io::Result<(usize, u64, OsString, bool)> {
    let invalid = io::ErrorKind::InvalidData;
    if record.len() < size_of::<USN_RECORD_V2>() {
        return Err(invalid.into());
    }
    // USN_RECORD_V2 contains only integers. The variable-length UTF-16 tail
    // is bounded by RecordLength rather than the fixed-size struct.
    let header = unsafe { record.as_ptr().cast::<USN_RECORD_V2>().read_unaligned() };
    let len = header.RecordLength as usize;
    let start = header.FileNameOffset as usize;
    let end = start + header.FileNameLength as usize;
    if header.MajorVersion == 2
        && len >= size_of::<USN_RECORD_V2>()
        && len <= record.len()
        && header.FileNameLength == 0
    {
        return Ok((
            len,
            header.FileReferenceNumber,
            OsString::new(),
            header.Reason & (USN_REASON_FILE_CREATE | USN_REASON_RENAME_NEW_NAME) != 0,
        ));
    }
    if header.MajorVersion != 2
        || len > record.len()
        || start < std::mem::offset_of!(USN_RECORD_V2, FileName)
        || end > len
        || end == start
        || header.FileNameLength % 2 != 0
    {
        return Err(io::Error::new(
            invalid,
            format!(
                "USN v{} length {len}, name offsets {start}..{end}",
                header.MajorVersion
            ),
        ));
    }
    let wide: Vec<_> = record[start..end]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|v| u16::from_le_bytes(*v))
        .collect();
    let name = OsString::from_wide(&wide);
    let mut parts = Path::new(&name).components();
    if !matches!(parts.next(), Some(Component::Normal(_))) || parts.next().is_some() {
        return Err(invalid.into());
    }
    let subtree = header.Reason
        & (USN_REASON_FILE_CREATE | USN_REASON_RENAME_NEW_NAME | USN_REASON_BASIC_INFO_CHANGE)
        != 0;
    Ok((len, header.ParentFileReferenceNumber, name, subtree))
}
