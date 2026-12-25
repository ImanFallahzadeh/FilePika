use super::{Control, child, invalid, metadata};
use renamore::rename_exclusive;
use sevenz_rust2::{
    ArchiveEntry, ArchiveReader, ArchiveWriter,
    encoder_options::{AesEncoderOptions, Lzma2Options},
};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

const MAX_ENTRIES: usize = 100_000;
const MAX_BYTES: u64 = 16 * 1024 * 1024 * 1024;
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format {
    Zip,
    Seven,
    Rar,
    TarGz,
    Tar,
}
impl Format {
    pub fn detect(path: &Path) -> Option<Self> {
        let name = path.file_name()?.to_str()?.to_lowercase();
        [
            (".zip", Self::Zip),
            (".7z", Self::Seven),
            (".rar", Self::Rar),
            (".tar.gz", Self::TarGz),
            (".tgz", Self::TarGz),
            (".tar", Self::Tar),
        ]
        .into_iter()
        .find(|(suffix, _)| name.ends_with(suffix))
        .map(|(_, fmt)| fmt)
    }
}

fn member(base: &Path, name: &str) -> io::Result<PathBuf> {
    if name.len() > 4096 || name.contains([':', '\0']) || name.starts_with(['/', '\\']) {
        return Err(invalid("Unsafe archive path"));
    }
    let mut path = base.to_owned();
    for part in name.split(['/', '\\']) {
        if part.is_empty() || part == "." {
            continue;
        }
        path = child(&path, part)?;
    }
    Ok(path)
}
fn check_count(count: usize) -> io::Result<()> {
    if count > MAX_ENTRIES {
        Err(invalid("Archive exceeds 100,000 entries"))
    } else {
        Ok(())
    }
}
fn archive_error(e: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, e.to_string())
}

struct Input<'a> {
    file: File,
    control: &'a Control,
}
impl Read for Input<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        // Avoid Interrupted here: many codec loops retry that error indefinitely.
        if self.control.cancelled() {
            return Err(io::Error::other("Cancelled"));
        }
        let n = self.file.read(buf)?;
        self.control.progress.lock().unwrap().bytes += n as u64;
        Ok(n)
    }
}

fn private_stage() -> tempfile::Builder<'static, 'static> {
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    builder.prefix(".filepika-");
    builder
}
type Member = (PathBuf, String, bool, u64);
fn collect_entries(sources: &[PathBuf], c: &Control) -> io::Result<Vec<Member>> {
    if sources.is_empty() {
        return Err(invalid("Select items to compress"));
    }
    let mut pending = vec![];
    let mut seen = HashSet::new();
    for path in sources {
        let file = path
            .file_name()
            .and_then(|x| x.to_str())
            .ok_or_else(|| invalid("Expected a UTF-8 file name"))?;
        if !seen.insert(file.to_lowercase()) {
            return Err(invalid("Duplicate source names"));
        }
        pending.push((path.clone(), file.to_owned()));
    }
    let mut entries = vec![];
    let mut total = 0u64;
    while let Some((path, key)) = pending.pop() {
        c.check()?;
        if path.file_name().unwrap().to_string_lossy().contains('\\') {
            return Err(invalid("Unsupported backslash in name"));
        }
        member(Path::new(""), &key)?;
        let meta = metadata(&path)?;
        if meta.is_dir() {
            for result in fs::read_dir(&path)? {
                c.check()?;
                let entry = result?;
                let file = entry
                    .file_name()
                    .into_string()
                    .map_err(|_| invalid("Expected a UTF-8 file name"))?;
                pending.push((entry.path(), format!("{key}/{file}")));
                check_count(entries.len() + pending.len() + 1)?;
            }
        } else {
            total = total
                .checked_add(meta.len())
                .ok_or_else(|| invalid("Archive too large"))?;
        }
        entries.push((path, key, meta.is_dir(), meta.len()));
        check_count(entries.len())?;
    }
    c.progress.lock().unwrap().size = total;
    Ok(entries)
}

pub(super) fn write_tar(sources: &[PathBuf], out: impl Write, c: &Control) -> io::Result<()> {
    let mut tar = tar::Builder::new(out);
    for (path, key, dir, len) in collect_entries(sources, c)? {
        c.check()?;
        c.file(&path);
        let info = metadata(&path)?;
        if info.is_dir() != dir || (!dir && info.len() != len) {
            return Err(invalid("Source changed."));
        }
        let mut header = tar::Header::new_gnu();
        header.set_mode(if dir { 0o700 } else { 0o600 });
        header.set_size(if dir { 0 } else { len });
        if dir {
            header.set_entry_type(tar::EntryType::Directory);
            tar.append_data(&mut header, key, io::empty())?;
        } else {
            header.set_entry_type(tar::EntryType::Regular);
            let mut input = Input {
                file: File::open(path)?,
                control: c,
            }
            .take(len);
            tar.append_data(&mut header, key, &mut input)?;
            if input.limit() != 0 {
                return Err(invalid("Source changed."));
            }
        }
    }
    tar.finish()
}

pub fn create(
    sources: &[PathBuf],
    parent: &Path,
    name: &str,
    password: &str,
    c: &Control,
) -> io::Result<PathBuf> {
    let target = child(parent, name)?;
    if target.try_exists()? {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    let entries = collect_entries(sources, c)?;
    let stage = private_stage().tempdir_in(parent)?;
    let payload = stage.path().join("archive");
    let file = File::create_new(&payload)?;
    match Format::detect(&target) {
        Some(Format::Zip) => {
            let mut writer = ZipWriter::new(file);
            for (path, key, dir, size) in entries {
                c.check()?;
                c.file(&path);
                let mut opts = SimpleFileOptions::default().large_file(size >= u32::MAX as u64);
                if dir {
                    writer.add_directory(key, opts).map_err(archive_error)?;
                    continue;
                }
                if !password.is_empty() {
                    opts = opts.with_aes_encryption(zip::AesMode::Aes256, password);
                }
                writer.start_file(key, opts).map_err(archive_error)?;
                io::copy(
                    &mut Input {
                        file: File::open(path)?,
                        control: c,
                    },
                    &mut writer,
                )?;
            }
            writer.finish().map_err(archive_error)?.sync_all()?;
        }
        Some(Format::Seven) => {
            let mut writer = ArchiveWriter::new(file).map_err(archive_error)?;
            let mut methods = vec![];
            if !password.is_empty() {
                methods.push(AesEncoderOptions::new(password.into()).into());
            }
            methods.push(Lzma2Options::from_level(3).into());
            writer.set_content_methods(methods);
            writer.set_encrypt_header(!password.is_empty());
            for (path, key, dir, _) in entries {
                c.check()?;
                c.file(&path);
                let (entry, reader) = if dir {
                    (ArchiveEntry::new_directory(&key), None)
                } else {
                    (
                        ArchiveEntry::new_file(&key),
                        Some(Input {
                            file: File::open(path)?,
                            control: c,
                        }),
                    )
                };
                writer
                    .push_archive_entry(entry, reader)
                    .map_err(archive_error)?;
            }
            writer.finish()?.sync_all()?;
        }
        _ => return Err(invalid("Choose .zip or .7z")),
    }
    c.check()?;
    rename_exclusive(payload, &target)?;
    Ok(target)
}

struct Output<'a> {
    file: File,
    left: u64,
    c: &'a Control,
}
impl Write for Output<'_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if self.c.cancelled() {
            return Err(io::Error::other("Cancelled"));
        }
        if data.len() as u64 > self.left {
            return Err(invalid("Archive entry exceeded its declared size"));
        }
        let n = self.file.write(data)?;
        self.left -= n as u64;
        self.c.progress.lock().unwrap().bytes += n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}
struct Unpack<'a> {
    root: &'a Path,
    c: &'a Control,
    count: usize,
    total: u64,
    limit: u64,
}
impl Unpack<'_> {
    fn entry(
        &mut self,
        name: &str,
        dir: bool,
        size: u64,
        write: impl FnOnce(&mut dyn Write) -> io::Result<()>,
    ) -> io::Result<()> {
        self.c.check()?;
        self.count += 1;
        check_count(self.count)?;
        let path = member(self.root, name)?;
        if dir {
            fs::create_dir_all(path)?;
            return Ok(());
        }
        if path == self.root {
            return Err(invalid("Missing file name"));
        }
        if size > self.limit - self.total {
            return Err(invalid("Archive exceeds extraction size limit"));
        }
        self.total += size;
        self.c.file(&path);

        fs::create_dir_all(path.parent().unwrap())?;
        let mut output = Output {
            file: File::create_new(path)?,
            left: size,
            c: self.c,
        };
        write(&mut output)?;
        if output.left != 0 {
            return Err(invalid("Truncated archive entry"));
        }
        output.flush()
    }
    fn set_size(&self, size: u128) -> io::Result<()> {
        if size > self.limit as u128 {
            return Err(invalid("Archive exceeds extraction size limit"));
        }
        self.c.progress.lock().unwrap().size = size as u64;
        Ok(())
    }
    fn decode(&mut self, source: &Path, password: &str) -> io::Result<()> {
        let file = File::open(source)?;
        match Format::detect(source).ok_or_else(|| invalid("Unsupported archive"))? {
            Format::Zip => {
                let mut zip = ZipArchive::new(file).map_err(archive_error)?;
                check_count(zip.len())?;
                self.set_size(zip.decompressed_size().unwrap_or_default())?;
                for i in 0..zip.len() {
                    self.c.check()?;
                    let mut entry = if password.is_empty() {
                        zip.by_index(i)
                    } else {
                        zip.by_index_decrypt(i, password.as_bytes())
                    }
                    .map_err(archive_error)?;
                    if entry.is_symlink() {
                        return Err(invalid("Archive links are unsupported"));
                    }
                    let name = entry.name().map_err(archive_error)?.into_owned();
                    self.entry(&name, entry.is_dir(), entry.size(), |out| {
                        io::copy(&mut entry, out).map(|_| ())
                    })?;
                }
            }
            Format::Seven => {
                let mut reader =
                    ArchiveReader::new(file, password.into()).map_err(archive_error)?;
                check_count(reader.archive().files.len())?;
                self.set_size(reader.archive().files.iter().map(|e| e.size as u128).sum())?;
                reader
                    .for_each_entries(|entry, stream| {
                        if entry.is_anti_item
                            || entry.windows_attributes & 0x400 != 0
                            || entry.windows_attributes >> 28 == 10
                        {
                            return Err(
                                invalid("Archive links and anti-items are unsupported").into()
                            );
                        }
                        self.entry(&entry.name, entry.is_directory, entry.size, |out| {
                            io::copy(stream, out).map(|_| ())
                        })?;
                        Ok(true)
                    })
                    .map_err(archive_error)?;
            }
            Format::Rar => {
                let mut rar = rar_reader::Archive::new(file).map_err(archive_error)?;
                check_count(rar.entries().len())?;
                self.set_size(rar.entries().iter().map(|e| e.size as u128).sum())?;
                for i in 0..rar.entries().len() {
                    let e = &rar.entries()[i];
                    if !e.is_file() && !e.is_dir() {
                        return Err(invalid("Archive links are unsupported"));
                    }
                    let name = e.name.clone();
                    self.entry(&name, e.is_dir(), e.size, |out| {
                        rar.extract(i, out).map(|_| ()).map_err(archive_error)
                    })?;
                }
            }
            format => {
                let input: Box<dyn Read> = if format == Format::TarGz {
                    Box::new(flate2::read::MultiGzDecoder::new(file))
                } else {
                    Box::new(file)
                };
                let mut archive = tar::Archive::new(input);
                for result in archive.entries()? {
                    let mut entry = result?;
                    let ty = entry.header().entry_type();
                    if !ty.is_dir() && !ty.is_file() {
                        return Err(invalid("Tar links and special files are unsupported"));
                    }
                    let name = entry
                        .path()?
                        .to_str()
                        .ok_or_else(|| invalid("Invalid tar path"))?
                        .to_owned();
                    self.entry(&name, ty.is_dir(), entry.size(), |out| {
                        io::copy(&mut entry, out).map(|_| ())
                    })?;
                }
                // TAR ends at a zero block. Finish the gzip stream to verify its trailer.
                if format == Format::TarGz {
                    let mut tail = archive.into_inner();
                    let mut padding = [0u8; 8192];
                    let mut remaining = 1024 * 1024;
                    loop {
                        self.c.check()?;
                        let n = tail.read(&mut padding)?;
                        if n == 0 {
                            break;
                        }
                        if n > remaining || padding[..n].iter().any(|&b| b != 0) {
                            return Err(invalid("Unexpected data after TAR end"));
                        }
                        remaining -= n;
                    }
                }
            }
        }
        Ok(())
    }
}

fn unpack(source: &Path, root: &Path, password: &str, c: &Control, limit: u64) -> io::Result<()> {
    c.check()?;
    if !metadata(source)?.is_file() {
        return Err(invalid("Expected an archive file"));
    }
    Unpack {
        root,
        c,
        count: 0,
        total: 0,
        limit,
    }
    .decode(source, password)?;
    c.check()
}

pub fn browse(source: &Path, password: &str, c: &Control) -> io::Result<tempfile::TempDir> {
    let stage = private_stage().prefix("filepika-view-").tempdir()?;
    unpack(source, stage.path(), password, c, 2 * 1024 * 1024 * 1024)?;
    Ok(stage)
}

pub fn extract(
    source: &Path,
    parent: &Path,
    folder: Option<&str>,
    password: &str,
    c: &Control,
) -> io::Result<PathBuf> {
    let target = folder.map(|name| child(parent, name)).transpose()?;
    if let Some(path) = &target {
        ensure_free(path)?;
    }
    let stage = private_stage().tempdir_in(parent)?;
    let payload = stage.path().join("contents");
    fs::create_dir(&payload)?;
    unpack(source, &payload, password, c, MAX_BYTES)?;
    if let Some(path) = target {
        rename_exclusive(payload, &path)?;
        return Ok(path);
    }
    // Validate every destination before committing any top-level item.
    let mut moves = vec![];
    for entry in fs::read_dir(&payload)? {
        let entry = entry?;
        let dest = parent.join(entry.file_name());
        ensure_free(&dest)?;
        moves.push((entry.path(), dest));
    }
    c.check()?;
    for (n, (from, to)) in moves.into_iter().enumerate() {
        rename_exclusive(from, to).map_err(|err| {
            io::Error::new(
                err.kind(),
                format!("Extracted {n} items before failure: {err}"),
            )
        })?;
    }
    Ok(parent.to_owned())
}
fn ensure_free(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("Already exists: {}", path.display()),
        )),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn round_trip() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let folder = root.join("dir");
        fs::create_dir_all(folder.join("empty")).unwrap();
        fs::write(folder.join("file"), b"hello").unwrap();
        fs::write(root.join("zero"), []).unwrap();
        for (name, pwd) in [
            ("one.zip", ""),
            ("two.7z", ""),
            ("three.zip", "secret"),
            ("four.7z", "secret"),
        ] {
            let c = Control::default();
            let src = create(&[folder.clone(), root.join("zero")], root, name, pwd, &c).unwrap();
            if !pwd.is_empty() {
                assert!(extract(&src, root, Some("wrong"), "bad", &Control::default()).is_err());
                assert!(!root.join("wrong").exists());
            }
            let out = extract(
                &src,
                root,
                Some(&format!("{name}-out")),
                pwd,
                &Control::default(),
            )
            .unwrap();
            assert_eq!(fs::read(out.join("dir/file")).unwrap(), b"hello");
            assert!(out.join("dir/empty").is_dir());
            assert!(out.join("zero").is_file());
        }
    }
    #[test]
    fn tgz_and_conflicts() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let src = root.join("test.tar.gz");
        fs::write(root.join("a"), "original").unwrap();
        let mut builder = tar::Builder::new(flate2::write::GzEncoder::new(
            File::create(&src).unwrap(),
            Default::default(),
        ));
        for key in ["b", "a"] {
            builder.append_path_with_name(root.join("a"), key).unwrap();
        }
        builder.into_inner().unwrap().finish().unwrap();
        let c = Control::default();
        let view = browse(&src, "", &c).unwrap();
        assert_eq!(fs::read(view.path().join("b")).unwrap(), b"original");
        assert!(extract(&src, root, None, "", &c).is_err());
        assert!(!root.join("b").exists());
        fs::remove_file(root.join("a")).unwrap();
        c.cancel();
        assert!(extract(&src, root, None, "", &c).is_err());
        assert!(!root.join("a").exists());
        extract(&src, root, None, "", &Control::default()).unwrap();
        assert!(root.join("b").exists());
        let mut truncated = fs::read(&src).unwrap();
        truncated.pop();
        fs::write(&src, truncated).unwrap();
        assert!(browse(&src, "", &Control::default()).is_err());
    }
    #[test]
    fn stored_rar5() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("sample.rar");
        // RAR5 main header, stored file with CRC32 and end marker.
        fs::write(
            &path,
            [
                82, 97, 114, 33, 26, 7, 1, 0, 197, 26, 51, 50, 3, 1, 0, 0, 211, 193, 84, 5, 18, 2,
                2, 5, 4, 5, 0, 134, 166, 16, 54, 0, 1, 5, 97, 46, 116, 120, 116, 104, 101, 108,
                108, 111, 29, 119, 86, 81, 3, 5, 4, 0,
            ],
        )
        .unwrap();
        let view = browse(&path, "", &Control::default()).unwrap();
        assert_eq!(fs::read(view.path().join("a.txt")).unwrap(), b"hello");
    }
    #[test]
    fn traversal() {
        for path in [
            "../escape",
            "dir/../../out",
            r"..\bad",
            "/root",
            "C:/windows",
            "a:stream",
        ] {
            assert!(member(Path::new("base"), path).is_err());
        }
    }
}
