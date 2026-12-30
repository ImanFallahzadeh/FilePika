//! Small, portable, in-memory vaults. Only the age ciphertext is staged during edits.
use super::*;
use age::{Decryptor, Encryptor, secrecy::SecretString};
use sha2::{Digest, Sha256};
use std::{fs::File, sync::Arc};
use zeroize::Zeroizing;

const MAGIC: &[u8; 8] = b"FPVAULT1";
const LIMIT: u64 = 128 * 1024 * 1024;
const MAX_ITEMS: usize = 4096;
const DIRECTORY: u64 = u64::MAX;
type Item = Option<Arc<Zeroizing<Vec<u8>>>>;
type Tree = std::collections::BTreeMap<PathBuf, Item>;

pub struct Vault {
    path: PathBuf,
    password: Zeroizing<String>,
    tree: Tree,
    revision: Option<[u8; 32]>,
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
    if tree.len() >= MAX_ITEMS {
        return Err(invalid("Vault limit is 4,096 items."));
    }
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
fn size(tree: &Tree) -> u64 {
    tree.values().flatten().map(|b| b.len() as u64).sum()
}
fn read_bytes(input: &mut impl Read, len: u64, total: &mut u64, c: &Control) -> io::Result<Item> {
    if len == DIRECTORY {
        return Ok(None);
    }
    if len > LIMIT - *total {
        return Err(invalid("Vault contents cannot exceed 128 MiB."));
    }
    *total += len;
    let mut data = Zeroizing::new(vec![0; len as usize]);
    for chunk in data.chunks_mut(65536) {
        c.check()?;
        input.read_exact(chunk)?;
    }
    Ok(Some(Arc::new(data)))
}

fn import(
    tree: &mut Tree,
    folder: &Path,
    sources: &[PathBuf],
    vault: &Path,
    c: &Control,
) -> io::Result<()> {
    let mut total = size(tree);
    let mut stack = Vec::new();
    if sources.len() > MAX_ITEMS - tree.len() {
        return Err(invalid("Vault limit is 4,096 items."));
    }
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
                if stack.len() + tree.len() >= MAX_ITEMS {
                    return Err(invalid("Vault limit is 4,096 items."));
                }
                stack.push((entry?.path(), path.clone()));
            }
        } else {
            if vault.try_exists()? && same_file::is_same_file(vault, &source)? {
                return Err(invalid("Cannot import the vault into itself."));
            }
            let mut input = File::open(&source)?;
            let bytes = read_bytes(&mut input, meta.len(), &mut total, c)?;
            if input.read(&mut [0])? != 0 {
                return Err(invalid("Source changed during import."));
            }
            insert(tree, path, bytes)?;
        }
    }
    Ok(())
}

// A versioned, length-delimited payload inside age. All lengths are bounded before allocation.
fn write_tree(tree: &Tree, mut out: impl Write, c: &Control) -> io::Result<()> {
    out.write_all(MAGIC)?;
    out.write_all(&(tree.len() as u32).to_le_bytes())?;
    for (path, item) in tree {
        c.check()?;
        let name = path.to_str().unwrap().replace('\\', "/");
        out.write_all(&(name.len() as u32).to_le_bytes())?;
        out.write_all(name.as_bytes())?;
        out.write_all(
            &item
                .as_ref()
                .map_or(DIRECTORY, |d| d.len() as u64)
                .to_le_bytes(),
        )?;
        if let Some(data) = item {
            for chunk in data.chunks(65536) {
                c.check()?;
                out.write_all(chunk)?
            }
        }
    }
    Ok(())
}
fn read_tree(mut input: impl Read, c: &Control) -> io::Result<Tree> {
    fn read<const N: usize>(r: &mut impl Read) -> io::Result<[u8; N]> {
        let mut b = [0; N];
        r.read_exact(&mut b)?;
        Ok(b)
    }
    if &read::<8>(&mut input)? != MAGIC {
        return Err(invalid("Unsupported vault format."));
    }
    let count = u32::from_le_bytes(read(&mut input)?) as usize;
    if count > MAX_ITEMS {
        return Err(invalid("Too many vault items."));
    }
    let mut tree = Tree::new();
    let mut total = 0;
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
        let data = read_bytes(&mut input, len, &mut total, c)?;
        insert(&mut tree, path, data)?;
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
impl Vault {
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
        c.check()?;
        let meta = metadata(&path)?;
        if !meta.is_file() || meta.len() > LIMIT + 8 * 1024 * 1024 {
            return Err(invalid("Invalid vault file."));
        }
        let mut file = File::open(&path)?;
        let revision = Some(fingerprint(&mut file, c)?);
        let bad = || invalid("Wrong passphrase or damaged vault.");
        let decoder = Decryptor::new(io::BufReader::new(file)).map_err(|_| bad())?;
        if !decoder.is_scrypt() {
            return Err(bad());
        }
        let mut identity = age::scrypt::Identity::new(SecretString::from(password.to_string()));
        identity.set_max_work_factor(20);
        let input = decoder
            .decrypt(std::iter::once(&identity as &dyn age::Identity))
            .map_err(|_| bad())?;
        let tree = read_tree(input, c)?;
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
    pub fn bytes(&self) -> u64 {
        size(&self.tree)
    }
    pub fn list(&self, folder: &Path) -> impl Iterator<Item = (&Path, Option<usize>)> {
        self.tree
            .iter()
            .filter(move |(p, _)| p.parent() == Some(folder))
            .map(|(p, d)| (p.as_path(), d.as_ref().map(|b| b.len())))
    }
    pub fn edit(&mut self, edit: Edit, c: &Control) -> io::Result<()> {
        c.check()?;
        let mut next = self.tree.clone();
        let mut pass = &self.password;
        match &edit {
            Edit::Folder(path) => insert(&mut next, path.clone(), None)?,
            Edit::Remove(path) => {
                if !next.contains_key(path) {
                    return Err(invalid("Item no longer exists."));
                }
                next.retain(|p, _| !p.starts_with(path));
            }
            Edit::Import { folder, sources } => import(&mut next, folder, sources, &self.path, c)?,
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
        write_tree(&next, &mut writer, c)?;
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
        for (key, item) in self.tree.iter().filter(|(p, _)| p.starts_with(path)) {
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
                for chunk in data.chunks(65536) {
                    c.check()?;
                    file.write_all(chunk)?
                }
                file.sync_all()?;
            } else {
                fs::create_dir(out)?;
            }
        }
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
        let mut stale = Vault::unlock(path.clone(), pass(), &c).unwrap();
        assert_eq!(stale.bytes(), 21);
        let other = Zeroizing::new("a replacement passphrase".to_owned());
        v.edit(Edit::Password(other.clone()), &c).unwrap();
        assert!(Vault::unlock(path.clone(), pass(), &c).is_err());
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
        invalid.extend((LIMIT + 1).to_le_bytes());
        assert!(read_tree(&invalid[..], &c).is_err());
        assert!(Vault::create(path.clone(), Zeroizing::new("short".into()), &[], &c).is_err());
        c.cancel();
        assert!(Vault::create(path.clone(), pass(), &[], &c).is_err());
        assert!(!path.exists());
    }
}
