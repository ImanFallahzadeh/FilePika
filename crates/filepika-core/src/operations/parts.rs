//! Portable, numbered raw parts. Only the selected directory is read on merge.
use super::*;
use serde::{Deserialize, Serialize};

pub const MANIFEST: &str = "FilePika.fpsplit";
#[derive(Serialize, Deserialize)]
struct Manifest {
    version: u32,
    name: String,
    bytes: u64,
    part_bytes: u64,
    sha256: String,
}
fn regular(path: &Path) -> io::Result<fs::Metadata> {
    let m = metadata(path)?;
    if !m.is_file() {
        return Err(invalid("Select a regular file."));
    }
    Ok(m)
}
fn part(dir: &Path, n: u64) -> PathBuf {
    dir.join(format!("{n:06}.part"))
}

struct Stream<'a> {
    control: &'a Control,
    sha: Sha256,
    buf: Vec<u8>,
}
impl<'a> Stream<'a> {
    fn new(control: &'a Control, total: u64) -> Self {
        *control.progress.lock().unwrap() = Progress {
            size: total,
            ..Default::default()
        };
        Self {
            control,
            sha: Sha256::new(),
            buf: vec![0; 256 * 1024],
        }
    }
    fn copy(&mut self, from: &mut fs::File, to: &mut fs::File, mut left: u64) -> io::Result<()> {
        while left > 0 {
            self.control.check()?;
            let n = left.min(self.buf.len() as u64) as usize;
            let block = &mut self.buf[..n];
            from.read_exact(block)?;
            to.write_all(block)?;
            self.sha.update(&*block);
            self.control.progress.lock().unwrap().bytes += n as u64;
            left -= n as u64;
        }
        Ok(())
    }
    fn digest(self) -> String {
        self.sha
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }
}

pub fn split(path: &Path, part_bytes: u64, c: &Control) -> io::Result<PathBuf> {
    c.check()?;
    let before = regular(path)?;
    if part_bytes == 0 || before.len() == 0 {
        return Err(invalid("File and part size must be nonzero."));
    }
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| invalid("Expected a UTF-8 filename."))?;
    let dir = path.parent().ok_or_else(|| invalid("Missing folder."))?;
    child(dir, name)?;
    let output = path.with_added_extension("parts");
    if output.try_exists()? {
        return Err(invalid("Parts folder already exists."));
    }
    let stage = tempfile::tempdir_in(dir)?;
    let mut input = fs::File::open(path)?;
    let mut stream = Stream::new(c, before.len());
    let mut left = before.len();
    for i in 1..=left.div_ceil(part_bytes) {
        c.check()?;
        let target = part(stage.path(), i);
        c.file(&target);
        let mut file = fs::File::create_new(target)?;
        let n = left.min(part_bytes);
        stream.copy(&mut input, &mut file, n)?;
        file.sync_all()?;
        left -= n;
    }
    if input.read(&mut [0])? != 0
        || input.metadata()?.modified()? != before.modified()?
        || regular(path)?.modified()? != before.modified()?
    {
        return Err(invalid("Source changed while splitting."));
    }
    let manifest = Manifest {
        version: 1,
        name: name.into(),
        bytes: before.len(),
        part_bytes,
        sha256: stream.digest(),
    };
    let mut file = fs::File::create_new(stage.path().join(MANIFEST))?;
    serde_json::to_writer_pretty(&mut file, &manifest)?;
    file.sync_all()?;
    drop(file);
    c.check()?;
    rename_exclusive(stage.path(), &output)?;
    let _ = stage.keep();
    Ok(output)
}

pub fn merge(path: &Path, name: &str, c: &Control) -> io::Result<PathBuf> {
    c.check()?;
    if regular(path)?.len() > 65536 {
        return Err(invalid("Invalid split manifest."));
    }
    let m: Manifest = serde_json::from_reader(fs::File::open(path)?.take(65537))?;
    if m.version != 1
        || m.part_bytes == 0
        || m.bytes == 0
        || m.sha256.len() != 64
        || !m.sha256.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(invalid("Invalid split manifest."));
    }
    let dir = path.parent().ok_or_else(|| invalid("Missing folder."))?;
    child(dir, &m.name)?;
    let output = child(dir, name)?;
    if output.try_exists()? {
        return Err(invalid("Output already exists in this folder."));
    }
    let mut stage = tempfile::NamedTempFile::new_in(dir)?;
    let mut stream = Stream::new(c, m.bytes);
    let mut left = m.bytes;
    for i in 1..=left.div_ceil(m.part_bytes) {
        c.check()?;
        let source = part(dir, i);
        c.file(&source);
        let n = left.min(m.part_bytes);
        let meta =
            regular(&source).map_err(|e| io::Error::new(e.kind(), format!("Part {i}: {e}")))?;
        if meta.len() != n {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("Wrong size for part {i}."),
            ));
        }
        let mut input = fs::File::open(&source)?;
        stream.copy(&mut input, stage.as_file_mut(), n)?;
        if input.read(&mut [0])? != 0 {
            return Err(invalid("Part changed during merge."));
        }
        left -= n;
    }
    if !stream.digest().eq_ignore_ascii_case(&m.sha256) {
        return Err(invalid("SHA-256 mismatch. Check the numbered parts."));
    }
    stage.as_file().sync_all()?;
    c.check()?;
    stage.persist_noclobber(&output).map_err(|e| e.error)?;
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip_and_conflicts() {
        for size in [1, 512 * 1024, 512 * 1024 + 7] {
            let tmp = tempfile::tempdir().unwrap();
            let src = tmp.path().join("Résumé.bin");
            let bytes: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
            fs::write(&src, &bytes).unwrap();
            let c = Control::default();
            let dir = split(&src, 256 * 1024, &c).unwrap();
            assert!(split(&src, 256 * 1024, &c).is_err());
            let manifest = dir.join(MANIFEST);
            let out = merge(&manifest, "restored", &c).unwrap();
            assert_eq!(fs::read(out).unwrap(), bytes);
            assert_eq!(c.snapshot().bytes, size as u64);
            assert!(merge(&manifest, "restored", &c).is_err());
            assert_eq!(fs::read(src).unwrap(), bytes);
        }
    }
    #[test]
    fn reject_damaged_missing_and_unsafe() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("a");
        fs::write(&src, b"abcdef").unwrap();
        let c = Control::default();
        assert!(split(&src, 0, &c).is_err());
        let dir = split(&src, 3, &c).unwrap();
        let manifest = dir.join(MANIFEST);
        fs::write(part(&dir, 2), b"xyz").unwrap();
        assert!(
            merge(&manifest, "restored", &c)
                .unwrap_err()
                .to_string()
                .contains("SHA-256")
        );
        fs::remove_file(part(&dir, 2)).unwrap();
        assert!(
            merge(&manifest, "restored", &c)
                .unwrap_err()
                .to_string()
                .contains("Part 2")
        );
        assert!(!dir.join("a").exists());
        fs::write(part(&dir, 2), b"def").unwrap();
        let mut m: Manifest = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
        m.name = "../escape".into();
        fs::write(&manifest, serde_json::to_vec(&m).unwrap()).unwrap();
        assert!(merge(&manifest, "restored", &c).is_err());
        assert!(!tmp.path().join("escape").exists());
        c.cancel();
        assert!(merge(&manifest, "restored", &c).is_err());
        assert!(split(&src, 3, &c).is_err());
    }
}
