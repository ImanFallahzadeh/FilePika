//! Only paths and sizes are indexed in memory. Payloads stream through age.
use super::*;
use age::{Decryptor, Encryptor, secrecy::SecretString};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs::File};
use zeroize::Zeroizing;

const MAGIC: &[u8; 8] = b"FPVAULT1";
const DIRECTORY: u64 = u64::MAX;
type Item = Option<u64>;
type Tree = BTreeMap<PathBuf, Item>;

pub struct Vault {
    path: PathBuf,
    password: Zeroizing<String>,
    tree: Tree,
    revision: Option<[u8; 32]>,
}

// An opt-in, process-local capability. Never serialized or sent to a platform API.
pub struct UnlockTicket {
    path: PathBuf,
    revision: [u8; 32],
    password: Zeroizing<String>,
}
impl UnlockTicket {
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn reopen(&self, c: &Control) -> io::Result<Vault> {
        Vault::unlock_revision(
            self.path.clone(),
            self.password.clone(),
            Some(self.revision),
            c,
        )
    }
    pub fn matches(&self, v: &Vault) -> bool {
        self.path == v.path && Some(self.revision) == v.revision
    }
}

pub enum Edit {
    Import {
        folder: PathBuf,
        sources: Vec<PathBuf>,
    },
    Folder(PathBuf),
    Remove(PathBuf),
    Password(Zeroizing<String>),
}

fn validate(path: &Path) -> io::Result<()> {
    let Some(raw) = path.to_str() else {
        return Err(invalid("Expected a Unicode path."));
    };
    if raw.is_empty() || raw.len() > 1024 || path.components().count() > 32 {
        return Err(invalid("Invalid vault path or nesting too deep."));
    }
    let mut clean = PathBuf::new();
    for part in path.iter() {
        let name = part.to_str().unwrap();
        if reserved_device(name)
            || name.contains([':', '*', '?', '"', '<', '>', '|'])
            || name.chars().any(char::is_control)
            || name.ends_with(['.', ' '])
        {
            return Err(invalid("Unsupported vault filename."));
        }
        clean = child(&clean, name)?;
    }
    if clean.as_os_str() != path.as_os_str() {
        return Err(invalid("Invalid vault path."));
    }
    Ok(())
}
fn insert(tree: &mut Tree, path: PathBuf, data: Item) -> io::Result<()> {
    validate(&path)?;
    let parent = path.parent().unwrap();
    if !parent.as_os_str().is_empty() && !matches!(tree.get(parent), Some(None)) {
        return Err(invalid("Missing vault folder."));
    }
    if tree.contains_key(&path) {
        return Err(invalid("An item with that name already exists."));
    }
    tree.insert(path, data);
    Ok(())
}
fn copy_exact(
    input: &mut dyn Read,
    out: &mut dyn Write,
    mut len: u64,
    c: &Control,
    buffer: &mut [u8],
) -> io::Result<()> {
    while len != 0 {
        c.check()?;
        let n = len.min(buffer.len() as u64) as usize;
        input.read_exact(&mut buffer[..n])?;
        out.write_all(&buffer[..n])?;
        len -= n as u64;
    }
    Ok(())
}

fn import(
    tree: &mut Tree,
    folder: &Path,
    sources: &[PathBuf],
    vault: &Path,
    c: &Control,
    files: &mut BTreeMap<PathBuf, PathBuf>,
) -> io::Result<()> {
    let mut stack = Vec::new();
    for source in sources {
        if metadata(source)?.is_dir() {
            check_destination(source, vault.parent().unwrap())?;
        }
        stack.push((source.clone(), folder.to_path_buf()));
    }
    while let Some((source, parent)) = stack.pop() {
        c.check()?;
        let name = source
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| invalid("Expected a Unicode filename."))?;
        let path = child(&parent, name)?;
        validate(&path)?;
        let meta = metadata(&source)?;
        if meta.is_dir() {
            insert(tree, path.clone(), None)?;
            for entry in fs::read_dir(source)? {
                c.check()?;
                stack.push((entry?.path(), path.clone()));
            }
        } else {
            if vault.try_exists()? && same_file::is_same_file(vault, &source)? {
                return Err(invalid("Cannot import the vault into itself."));
            }
            insert(tree, path.clone(), Some(meta.len()))?;
            files.insert(path, source);
        }
    }
    Ok(())
}

fn header(out: &mut impl Write, path: &Path, item: Item) -> io::Result<()> {
    let name = path.to_str().unwrap().replace('\\', "/");
    out.write_all(&(name.len() as u32).to_le_bytes())?;
    out.write_all(name.as_bytes())?;
    out.write_all(&item.unwrap_or(DIRECTORY).to_le_bytes())
}

// Consume every record (including skipped ones) and authenticate EOF before publishing.
fn read_tree(
    mut input: impl Read,
    c: &Control,
    mut visit: impl FnMut(&Path, Item, &mut dyn Read, &mut [u8]) -> io::Result<()>,
) -> io::Result<Tree> {
    let mut buffer = Zeroizing::new(vec![0; 128 * 1024]);
    fn read<const N: usize>(r: &mut impl Read) -> io::Result<[u8; N]> {
        let mut b = [0; N];
        r.read_exact(&mut b)?;
        Ok(b)
    }
    if &read::<8>(&mut input)? != MAGIC {
        return Err(invalid("Unsupported vault format."));
    }
    let count = u32::from_le_bytes(read(&mut input)?) as usize;
    let mut tree = Tree::new();
    let mut total = 0u64;
    for _ in 0..count {
        c.check()?;
        let len = u32::from_le_bytes(read(&mut input)?) as usize;
        if len > 1024 {
            return Err(invalid("Vault path too long."));
        }
        let mut bytes = Zeroizing::new(vec![0; len]);
        input.read_exact(&mut bytes)?;
        let name = std::str::from_utf8(&bytes).map_err(|_| invalid("Invalid vault name."))?;
        let mut path = PathBuf::new();
        for part in name.split('/') {
            path = child(&path, part)?
        }
        let len = u64::from_le_bytes(read(&mut input)?);
        let item = (len != DIRECTORY).then_some(len);
        let n = item.unwrap_or(0);
        total = total
            .checked_add(n)
            .ok_or_else(|| invalid("Invalid file lengths."))?;
        insert(&mut tree, path.clone(), item)?;
        let mut body = (&mut input).take(n);
        visit(&path, item, &mut body, &mut buffer)?;
        let left = body.limit();
        copy_exact(&mut body, &mut io::sink(), left, c, &mut buffer)?;
    }
    // Require authenticated EOF even if the declared item count has been satisfied.
    if input.read(&mut [0])? != 0 {
        return Err(invalid("Unexpected vault data."));
    }
    Ok(tree)
}

fn fingerprint(file: &mut File, c: &Control) -> io::Result<[u8; 32]> {
    use std::io::Seek;
    file.rewind()?;
    let mut hash = Sha256::new();
    let mut buf = vec![0; 65536];
    loop {
        c.check()?;
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    file.rewind()?;
    Ok(hash.finalize().into())
}

// Windows cannot replace an open destination. Serialize FilePika commits with a
// short-lived sibling lock while checking the original ciphertext and publishing.
struct CommitLock(PathBuf);
impl CommitLock {
    fn acquire(path: &Path) -> io::Result<Self> {
        let lock = path.with_added_extension("lock");
        fs::create_dir(&lock).map_err(|e| {
            if e.kind() == io::ErrorKind::AlreadyExists {
                invalid("Vault busy. Close other writers and check the .lock directory.")
            } else {
                e
            }
        })?;
        Ok(Self(lock))
    }
}
impl Drop for CommitLock {
    fn drop(&mut self) {
        let _ = fs::remove_dir(&self.0);
    }
}
fn open_snapshot(path: &Path, c: &Control) -> io::Result<(File, [u8; 32])> {
    if !metadata(path)?.is_file() {
        return Err(invalid("Invalid vault file."));
    }
    let mut file = File::open(path)?;
    let digest = fingerprint(&mut file, c)?;
    Ok((file, digest))
}
fn decrypted(file: File, password: &str) -> io::Result<impl Read> {
    let bad = || invalid("Wrong passphrase or damaged vault.");
    let decoder = Decryptor::new(io::BufReader::new(file)).map_err(|_| bad())?;
    if !decoder.is_scrypt() {
        return Err(bad());
    }
    let mut identity = age::scrypt::Identity::new(SecretString::from(password.to_owned()));
    identity.set_max_work_factor(20);
    decoder
        .decrypt(std::iter::once(&identity as &dyn age::Identity))
        .map_err(|_| bad())
}

impl Vault {
    fn scan(
        &self,
        c: &Control,
        visit: impl FnMut(&Path, Item, &mut dyn Read, &mut [u8]) -> io::Result<()>,
    ) -> io::Result<()> {
        let (file, digest) = open_snapshot(&self.path, c)?;
        if self.revision != Some(digest) {
            return Err(invalid("Vault changed elsewhere. Lock and reopen it."));
        }
        let index = read_tree(decrypted(file, &self.password)?, c, visit)?;
        if index != self.tree {
            return Err(invalid("Vault index changed."));
        }
        Ok(())
    }
    fn write_tree(
        &self,
        next: &Tree,
        files: &BTreeMap<PathBuf, PathBuf>,
        mut out: impl Write,
        c: &Control,
    ) -> io::Result<()> {
        out.write_all(MAGIC)?;
        let count =
            u32::try_from(next.len()).map_err(|_| invalid("Vault format entry count overflow."))?;
        out.write_all(&count.to_le_bytes())?;
        if self.revision.is_some() {
            self.scan(c, |path, item, input, buffer| {
                if next.contains_key(path) {
                    header(&mut out, path, item)?;
                    copy_exact(input, &mut out, item.unwrap_or(0), c, buffer)?;
                }
                Ok(())
            })?;
        }
        let mut buffer = Zeroizing::new(vec![0; 128 * 1024]);
        for (path, &item) in next {
            c.check()?;
            if self.tree.contains_key(path) {
                continue;
            }
            header(&mut out, path, item)?;
            if let Some(len) = item {
                let source = files.get(path).ok_or_else(|| invalid("Missing source."))?;
                let meta = metadata(source)?;
                if !meta.is_file() || meta.len() != len {
                    return Err(invalid("Source changed during import."));
                }
                let mut input = File::open(source)?;
                copy_exact(&mut input, &mut out, len, c, &mut buffer)?;
                if input.read(&mut [0])? != 0
                    || meta.modified().ok() != input.metadata()?.modified().ok()
                {
                    return Err(invalid("Source changed during import."));
                }
            }
        }
        Ok(())
    }

    pub fn create(
        path: PathBuf,
        password: Zeroizing<String>,
        sources: &[PathBuf],
        c: &Control,
    ) -> io::Result<Self> {
        if password.trim().chars().count() < 12 {
            return Err(invalid("Use at least 12 characters."));
        }
        if path.parent().is_none() || path.try_exists()? {
            return Err(invalid("Choose an unused vault filename."));
        }
        let mut v = Self {
            path,
            password,
            tree: Tree::new(),
            revision: None,
        };
        v.edit(
            Edit::Import {
                folder: PathBuf::new(),
                sources: sources.to_vec(),
            },
            c,
        )?;
        Ok(v)
    }
    pub fn unlock(path: PathBuf, password: Zeroizing<String>, c: &Control) -> io::Result<Self> {
        Self::unlock_revision(path, password, None, c)
    }
    fn unlock_revision(
        path: PathBuf,
        password: Zeroizing<String>,
        expected: Option<[u8; 32]>,
        c: &Control,
    ) -> io::Result<Self> {
        c.check()?;
        let (file, digest) = open_snapshot(&path, c)?;
        if expected.is_some_and(|old| old != digest) {
            return Err(invalid("Vault changed. Unlock with your passphrase."));
        }
        let revision = Some(digest);
        let tree = read_tree(decrypted(file, &password)?, c, |_, _, _, _| Ok(()))?;
        Ok(Self {
            path,
            password,
            tree,
            revision,
        })
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn ticket(&self) -> UnlockTicket {
        UnlockTicket {
            path: self.path.clone(),
            revision: self.revision.expect("committed vault"),
            password: self.password.clone(),
        }
    }
    pub fn bytes(&self) -> u64 {
        self.tree.values().flatten().copied().sum()
    }
    pub fn list(&self, folder: &Path) -> impl Iterator<Item = (&Path, Option<u64>)> {
        self.tree
            .iter()
            .filter(move |(p, _)| p.parent() == Some(folder))
            .map(|(p, d)| (p.as_path(), *d))
    }
    pub fn edit(&mut self, edit: Edit, c: &Control) -> io::Result<()> {
        c.check()?;
        let mut next = self.tree.clone();
        let mut files = BTreeMap::new();
        let mut pass = &self.password;
        match &edit {
            Edit::Folder(path) => insert(&mut next, path.clone(), None)?,
            Edit::Remove(path) => {
                if !next.contains_key(path) {
                    return Err(invalid("Item no longer exists."));
                }
                next.retain(|p, _| !p.starts_with(path));
            }
            Edit::Import { folder, sources } => {
                import(&mut next, folder, sources, &self.path, c, &mut files)?
            }
            Edit::Password(p) => pass = p,
        }
        if pass.trim().chars().count() < 12 {
            return Err(invalid("Use at least 12 characters."));
        }
        let mut stage = tempfile::Builder::new()
            .prefix(".fpvault-")
            .tempfile_in(self.path.parent().unwrap())?;
        let enc = Encryptor::with_user_passphrase(SecretString::from(pass.to_string()));
        let mut writer = enc.wrap_output(&mut stage)?;
        self.write_tree(&next, &files, &mut writer, c)?;
        writer.finish()?;
        stage.as_file().sync_all()?;
        let revision = fingerprint(stage.as_file_mut(), c)?;
        if let Some(old) = self.revision {
            let _guard = CommitLock::acquire(&self.path)?;
            metadata(&self.path)?;
            let mut original = File::options().read(true).write(true).open(&self.path)?;

            if fingerprint(&mut original, c)? != old {
                return Err(invalid("Vault changed elsewhere. Lock and reopen it."));
            }
            c.check()?;
            drop(original);
            stage.persist(&self.path).map_err(|e| e.error)?;
        } else {
            c.check()?;
            stage.persist_noclobber(&self.path).map_err(|e| e.error)?;
        }
        self.revision = Some(revision);
        self.tree = next;
        if let Edit::Password(p) = edit {
            self.password = p
        }
        Ok(())
    }
    pub fn export(&self, path: &Path, destination: &Path, c: &Control) -> io::Result<PathBuf> {
        c.check()?;
        if !self.tree.contains_key(path) || !metadata(destination)?.is_dir() {
            return Err(invalid("Invalid export selection."));
        }
        let name = path.file_name().unwrap();
        let target = destination.join(name);
        if target.try_exists()? {
            return Err(invalid("Destination exists. Choose another folder."));
        }
        let mut builder = tempfile::Builder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(fs::Permissions::from_mode(0o700));
        }
        let stage = builder.prefix(".fpvault-export-").tempdir_in(destination)?;
        self.scan(c, |key, item, input, buffer| {
            if !key.starts_with(path) {
                return Ok(());
            }
            c.check()?;
            let out = stage
                .path()
                .join(key.strip_prefix(path.parent().unwrap()).unwrap());
            if let Some(data) = item {
                let mut opts = File::options();
                #[cfg(unix)]
                {
                    use std::os::unix::fs::OpenOptionsExt;
                    opts.mode(0o600);
                }
                let mut file = opts.write(true).create_new(true).open(out)?;
                copy_exact(input, &mut file, data, c, buffer)?;
                file.sync_all()?;
            } else {
                fs::create_dir(out)?;
            }
            Ok(())
        })?;
        c.check()?;
        rename_exclusive(stage.path().join(name), &target)?;
        Ok(target)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn pass() -> Zeroizing<String> {
        Zeroizing::new("correct horse battery staple".to_string())
    }
    #[test]
    fn vault_encrypted_round_trip_edit_rekey_and_export() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let path = root.join("private.fpvault");
        let docs = root.join("private-docs");
        fs::create_dir(&docs).unwrap();
        fs::write(docs.join("note.md"), b"confidential document").unwrap();
        let c = Control::default();
        let mut v = Vault::create(path.clone(), pass(), std::slice::from_ref(&docs), &c).unwrap();
        let bytes = fs::read(&path).unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains("private-docs"));
        assert!(!String::from_utf8_lossy(&bytes).contains("confidential document"));
        assert!(Vault::create(path.clone(), pass(), &[], &c).is_err());
        assert!(v.export(Path::new("private-docs"), root, &c).is_err());
        let ticket = v.ticket();
        let mut stale = ticket.reopen(&c).unwrap();
        assert_eq!(stale.bytes(), 21);
        let other = Zeroizing::new("a replacement passphrase".to_owned());
        v.edit(Edit::Password(other.clone()), &c).unwrap();
        assert!(Vault::unlock(path.clone(), pass(), &c).is_err());
        assert!(ticket.reopen(&c).is_err());
        assert!(stale.edit(Edit::Folder("old".into()), &c).is_err());
        assert_eq!(stale.list(Path::new("")).count(), 1);
        let mut reopened = Vault::unlock(path.clone(), other, &c).unwrap();
        let dest = root.join("exports");
        fs::create_dir(&dest).unwrap();
        let exported = reopened
            .export(Path::new("private-docs"), &dest, &c)
            .unwrap();
        assert_eq!(
            fs::read(exported.join("note.md")).unwrap(),
            b"confidential document"
        );
        reopened
            .edit(Edit::Remove("private-docs".into()), &c)
            .unwrap();
        assert_eq!(reopened.bytes(), 0);
        assert!(docs.join("note.md").exists());
        let mut corrupt = fs::read(&path).unwrap();
        corrupt.pop();
        fs::write(&path, corrupt).unwrap();
        assert!(
            Vault::unlock(
                path,
                Zeroizing::new("a replacement passphrase".to_owned()),
                &c
            )
            .is_err()
        );
    }
    #[test]
    fn vault_large_stream_and_many_items() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("large.bin");
        let len = 129 * 1024 * 1024u64;
        let mut file = File::create(&source).unwrap();
        file.set_len(len).unwrap();
        use std::io::Seek;
        file.seek(io::SeekFrom::End(-4)).unwrap();
        file.write_all(b"tail").unwrap();
        drop(file);
        let c = Control::default();
        let path = dir.path().join("large.fpvault");
        let v = Vault::create(path.clone(), pass(), &[source], &c).unwrap();
        assert_eq!(v.bytes(), len);
        drop(v);
        let v = Vault::unlock(path, pass(), &c).unwrap();
        let dest = dir.path().join("out");
        fs::create_dir(&dest).unwrap();
        let mut out = File::open(v.export(Path::new("large.bin"), &dest, &c).unwrap()).unwrap();
        assert_eq!(out.metadata().unwrap().len(), len);
        out.seek(io::SeekFrom::End(-4)).unwrap();
        let mut tail = [0; 4];
        out.read_exact(&mut tail).unwrap();
        assert_eq!(&tail, b"tail");
        let mut records = Vec::from(MAGIC);
        records.extend(5000u32.to_le_bytes());
        for i in 0..5000 {
            header(&mut records, Path::new(&format!("file-{i}")), Some(0)).unwrap();
        }
        assert_eq!(
            read_tree(&records[..], &c, |_, _, _, _| Ok(()))
                .unwrap()
                .len(),
            5000
        );
    }
    #[test]
    fn vault_limits_traversal_and_cancel() {
        let c = Control::default();
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("vault.fpvault");
        for bad in [
            "NUL.txt",
            "../escape",
            "/root",
            "a/../b",
            "a:b",
            "x\\y/..",
            "",
        ] {
            assert!(validate(Path::new(bad)).is_err(), "{bad}");
        }
        let mut invalid = Vec::from(MAGIC);
        invalid.extend(1u32.to_le_bytes());
        invalid.extend(3u32.to_le_bytes());
        invalid.extend(b"abc");
        invalid.extend((u64::MAX - 1).to_le_bytes());
        assert!(read_tree(&invalid[..], &c, |_, _, _, _| Ok(())).is_err());
        assert!(Vault::create(path.clone(), Zeroizing::new("short".into()), &[], &c).is_err());
        c.cancel();
        assert!(Vault::create(path.clone(), pass(), &[], &c).is_err());
        assert!(!path.exists());
    }
}
