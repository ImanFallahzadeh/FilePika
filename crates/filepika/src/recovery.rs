//! Recovery data stays separate from the activity log. Snapshots are full copies.
pub mod bin;
use crate::settings::Settings;
use renamore::rename_exclusive;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

fn err(msg: &str) -> io::Error {
    io::Error::other(msg)
}
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
pub fn date(seconds: u64) -> String {
    jiff::Timestamp::from_second(seconds as i64)
        .map(|v| {
            v.to_zoned(jiff::tz::TimeZone::system())
                .strftime("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_else(|_| "Unknown".into())
}
fn regular(p: &Path) -> io::Result<fs::Metadata> {
    let m = fs::symlink_metadata(p)?;
    if !m.is_file() {
        return Err(err("Expected a regular file."));
    }
    Ok(m)
}
fn directory(p: &Path) -> io::Result<()> {
    if !fs::symlink_metadata(p)?.is_dir() {
        return Err(err("Choose a directory, not a link."));
    }
    Ok(())
}
fn mkdir(p: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.recursive(true).create(p)?;
    directory(p)
}

#[derive(Default, Serialize, Deserialize, Clone)]
pub struct Config {
    #[serde(default)]
    pub cleanup: Option<Cleanup>,
    pub protect: bool,
    pub plans: Vec<Plan>,
    pub stores: Vec<PathBuf>,
}
#[derive(Serialize, Deserialize, Clone)]
pub struct Cleanup {
    pub days: u64,
    pub since: u64,
    last: u64,
}
impl Cleanup {
    fn eligible(&self, deleted: i64, at: u64) -> bool {
        matches!(self.days, 30 | 90)
            && self.since > 0
            && deleted > 0
            && deleted as u64 > self.since
            && at.saturating_sub(deleted as u64) >= self.days * 86400
    }
}
#[derive(Serialize, Deserialize, Clone)]
pub struct Plan {
    pub source: PathBuf,
    pub store: PathBuf,
    pub minutes: u64,
    pub last: u64,
    pub status: String,
}
#[derive(Serialize, Deserialize, Clone)]
pub struct Version {
    pub source: PathBuf,
    pub created: u64,
    pub size: u64,
    digest: String,
    pub reason: String,
    #[serde(skip)]
    pub folder: PathBuf,
}
impl Version {
    pub fn payload(&self) -> PathBuf {
        self.folder.join("contents")
    }
    pub fn restore(&self, destination: Option<&Path>) -> io::Result<PathBuf> {
        directory(&self.folder)?;
        let parent = destination
            .or_else(|| self.source.parent())
            .ok_or_else(|| err("Choose a restore folder."))?;
        directory(parent)?;
        let mut copy = tempfile::NamedTempFile::new_in(parent)?;
        if stream(&self.payload(), copy.as_file_mut())? != self.digest {
            return Err(err("Snapshot checksum mismatch. Restore stopped."));
        }
        copy.as_file().sync_all()?;
        for n in 0..10_000 {
            let path = target(parent, &self.source, n)?;
            match copy.persist_noclobber(&path) {
                Ok(_) => return Ok(path),
                Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => copy = e.file,
                Err(e) => return Err(e.error),
            }
        }
        Err(err("No available restore name."))
    }
    pub fn remove(&self) -> io::Result<()> {
        directory(&self.folder)?;
        let current = load_version(self.folder.clone())?;
        if current.digest != self.digest
            || current.source != self.source
            || current.created != self.created
        {
            return Err(err("Version changed. Refresh first."));
        }
        fs::remove_file(self.payload())?;
        fs::remove_file(self.folder.join("version.json"))?;
        fs::remove_dir(&self.folder)
    }
}

fn target(parent: &Path, source: &Path, n: usize) -> io::Result<PathBuf> {
    let name = source
        .file_name()
        .ok_or_else(|| err("Missing original name."))?;
    if n == 0 {
        return Ok(parent.join(name));
    }
    let mut name = source.file_stem().unwrap().to_os_string();
    name.push(format!(" (restored {n})"));
    if let Some(ext) = source.extension() {
        name.push(".");
        name.push(ext);
    }
    Ok(parent.join(name))
}
fn stream(path: &Path, mut output: impl Write) -> io::Result<String> {
    let before = regular(path)?;
    let mut file = fs::File::open(path)?;
    let mut hash = Sha256::new();
    let mut bytes = 0u64;
    let mut buf = vec![0; 128 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        bytes += n as u64;
        if bytes > before.len() {
            return Err(err("File grew during backup."));
        }
        hash.update(&buf[..n]);
        output.write_all(&buf[..n])?;
    }
    let after = regular(path)?;
    if bytes != before.len()
        || before.len() != after.len()
        || before.modified().ok() != after.modified().ok()
    {
        return Err(err("File changed during backup. Retry when it is stable."));
    }
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

fn load_version(folder: PathBuf) -> io::Result<Version> {
    directory(&folder)?;
    let meta = folder.join("version.json");
    if regular(&meta)?.len() > 128 * 1024 {
        return Err(err("Invalid snapshot metadata."));
    }
    let mut v: Version = serde_json::from_reader(fs::File::open(meta)?)?;
    if !v.source.is_absolute()
        || v.source
            .components()
            .any(|c| c == std::path::Component::ParentDir)
        || v.source.file_name().is_none()
        || regular(&folder.join("contents"))?.len() != v.size
    {
        return Err(err("Invalid snapshot."));
    }
    v.folder = folder;
    Ok(v)
}
fn versions(store: &Path, warnings: &mut Vec<String>) -> io::Result<Vec<Version>> {
    directory(store)?;
    let mut entries = Vec::new();
    for item in fs::read_dir(store)? {
        let item = item?;
        if item.file_name().to_string_lossy().starts_with("version-") && item.file_type()?.is_dir()
        {
            match load_version(item.path()) {
                Ok(v) => entries.push(v),
                Err(e) => warnings.push(format!(
                    "Unreadable version · {} · {e}",
                    item.path().display()
                )),
            }
        }
    }
    entries.sort_by_key(|v| std::cmp::Reverse(v.created));
    Ok(entries)
}
fn validate(source: &Path, store: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(source)?;
    if !meta.is_dir() && !meta.is_file() {
        return Err(err("Choose a regular file or folder."));
    }
    let src = source.canonicalize()?;
    let dest = store.canonicalize()?;
    if dest.starts_with(&src) || src.starts_with(&dest) {
        return Err(err("Source and backup storage must be separate."));
    }
    Ok(())
}
fn capture(source: &Path, store: &Path, reason: &str) -> io::Result<usize> {
    validate(source, store)?;
    let mut latest = HashMap::new();
    for v in versions(store, &mut vec![])? {
        latest.entry(v.source.clone()).or_insert(v);
    }
    let mut stack = vec![source.to_owned()];
    let mut saved = 0;
    while let Some(path) = stack.pop() {
        let m = fs::symlink_metadata(&path)?;
        if m.is_symlink() {
            continue;
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if m.file_attributes() & 0x400 != 0 {
                return Err(err("Reparse points are unsupported in backups."));
            }
        }
        if m.is_dir() {
            for item in fs::read_dir(&path)? {
                stack.push(item?.path());
            }
        } else if m.is_file() {
            if path.to_str().is_none() {
                return Err(err("Backup needs UTF-8 paths."));
            }
            if let Some(old) = latest.get(&path)
                && old.size == m.len()
                && stream(&path, io::sink())? == old.digest
                && stream(&old.payload(), io::sink())? == old.digest
            {
                continue;
            }
            let mut builder = tempfile::Builder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                builder.permissions(fs::Permissions::from_mode(0o700));
            }
            let tmp = builder.prefix(".pending-").tempdir_in(store)?;
            let mut file = fs::File::create_new(tmp.path().join("contents"))?;
            let digest = stream(&path, &mut file)?;
            file.sync_all()?;
            let size = file.metadata()?.len();
            drop(file);
            let created = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos() as u64;
            let v = Version {
                source: path,
                created,
                size,
                digest,
                reason: reason.into(),
                folder: PathBuf::new(),
            };
            let mut meta = fs::File::create_new(tmp.path().join("version.json"))?;
            serde_json::to_writer(&mut meta, &v)?;
            meta.sync_all()?;
            drop(meta);
            rename_exclusive(tmp.path(), store.join(format!("version-{created}")))?;
            saved += 1;
        }
    }
    Ok(saved)
}

pub struct Home {
    root: PathBuf,
    local: PathBuf,
}
impl Home {
    pub fn new() -> io::Result<Self> {
        Ok(Self {
            root: Settings::directory()?.join("recovery"),
            local: dirs::data_local_dir()
                .ok_or_else(|| err("Missing local data folder."))?
                .join("FilePika/Versions"),
        })
    }
    pub fn config(&self) -> io::Result<Config> {
        match fs::File::open(self.root.join("plans.json")) {
            Ok(file) => Ok(serde_json::from_reader(file)?),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Config::default()),
            Err(e) => Err(e),
        }
    }
    fn save(&self, cfg: &Config) -> io::Result<()> {
        let mut tmp = tempfile::NamedTempFile::new_in(&self.root)?;
        serde_json::to_writer(&mut tmp, cfg)?;
        tmp.as_file().sync_all()?;
        tmp.persist(self.root.join("plans.json"))?;
        Ok(())
    }
    fn lock(&self) -> io::Result<fs::File> {
        mkdir(&self.root)?;
        let lock = fs::File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(self.root.join("lock"))?;
        lock.try_lock()
            .map_err(|_| err("Backup in progress. Try again shortly."))?;
        Ok(lock)
    }
    pub fn list(&self) -> io::Result<(Config, Vec<Version>, Vec<String>)> {
        let cfg = self.config()?;
        let mut all = vec![];
        let mut warnings = vec![];
        for store in std::iter::once(&self.local).chain(&cfg.stores) {
            match versions(store, &mut warnings) {
                Ok(v) => all.extend(v),
                Err(e) if store == &self.local && e.kind() == io::ErrorKind::NotFound => (),
                Err(e) => warnings.push(format!("{} · {e}", store.display())),
            }
        }
        all.sort_by_key(|v| std::cmp::Reverse(v.created));
        Ok((cfg, all, warnings))
    }
    pub fn snapshot(&self, path: &Path, reason: &str) -> io::Result<usize> {
        let _lock = self.lock()?;
        mkdir(&self.local)?;
        for store in self.config()?.stores {
            if store.try_exists()? {
                validate(path, &store)?;
            }
        }
        capture(path, &self.local, reason)
    }
    pub fn connect(&self, store: PathBuf) -> io::Result<()> {
        let _lock = self.lock()?;
        if versions(&store, &mut vec![])?.is_empty() {
            return Err(err(
                "Choose a FilePika Backups folder containing saved versions.",
            ));
        }
        let mut cfg = self.config()?;
        if !cfg.stores.contains(&store) && store != self.local {
            cfg.stores.push(store);
            self.save(&cfg)?;
        }
        Ok(())
    }
    pub fn toggle(&self) -> io::Result<()> {
        let _lock = self.lock()?;
        let mut cfg = self.config()?;
        cfg.protect = !cfg.protect;
        self.save(&cfg)
    }
    pub fn cleanup_after(&self, days: u64) -> io::Result<()> {
        let _lock = self.lock()?;
        let mut cfg = self.config()?;
        cfg.cleanup = match days {
            0 => None,
            30 | 90 => Some(Cleanup {
                days,
                since: now(),
                last: now(),
            }),
            _ => return Err(err("Unsupported cleanup window.")),
        };
        self.save(&cfg)
    }
    pub fn schedule(&self, source: PathBuf, destination: PathBuf, minutes: u64) -> io::Result<()> {
        let _lock = self.lock()?;
        let mut cfg = self.config()?;
        if cfg.plans.iter().any(|p| p.source == source) {
            return Err(err("This source already has a schedule."));
        }
        directory(&destination)?;
        let store = destination.join("FilePika Backups");
        if store.exists() {
            directory(&store)?;
        }
        let src = source.canonicalize()?;
        let dest = destination.canonicalize()?.join("FilePika Backups");
        if dest.starts_with(&src) || src.starts_with(&dest) {
            return Err(err("Choose a backup folder outside the source."));
        }
        for path in cfg.stores.iter().chain([&self.local]) {
            if path.try_exists()? {
                validate(&source, path)?;
            }
        }
        for plan in &cfg.plans {
            if let Ok(existing) = plan.source.canonicalize()
                && (dest.starts_with(&existing) || existing.starts_with(&dest))
            {
                return Err(err("This destination overlaps another backup source."));
            }
        }
        mkdir(&store)?;
        validate(&source, &store)?;
        if !cfg.stores.contains(&store) {
            cfg.stores.push(store.clone());
        }
        cfg.plans.push(Plan {
            source,
            store,
            minutes,
            last: 0,
            status: "Pending".into(),
        });
        self.save(&cfg)
    }
    pub fn stop(&self, source: &Path) -> io::Result<()> {
        let _lock = self.lock()?;
        let mut cfg = self.config()?;
        cfg.plans.retain(|p| p.source != source);
        self.save(&cfg)
    }
    pub fn run(&self, force: Option<&Path>) -> io::Result<()> {
        if !self.root.join("plans.json").try_exists()? {
            return Ok(());
        }
        let _lock = self.lock()?;
        let mut cfg = self.config()?;
        for i in 0..cfg.plans.len() {
            let plan = &mut cfg.plans[i];
            if !match force {
                Some(path) => path == plan.source,
                None => now().saturating_sub(plan.last) >= plan.minutes.saturating_mul(60),
            } {
                continue;
            }
            let backup = || {
                for other in cfg.stores.iter().chain([&self.local]) {
                    if *other != plan.store && other.try_exists()? {
                        validate(&plan.source, other)?;
                    }
                }
                capture(&plan.source, &plan.store, "Automatic")
            };
            plan.status = match backup() {
                Ok(count) => format!("{count} new versions"),
                Err(e) => format!("Failed · {e}"),
            };
            plan.last = now();
            self.save(&cfg)?;
        }
        if force.is_none()
            && let Some(policy) = &mut cfg.cleanup
            && now().saturating_sub(policy.last) >= 86400
        {
            let at = now();
            let expired: Vec<_> = bin::list()?
                .into_iter()
                .filter(|item| item.known_date() && policy.eligible(item.entry.time_deleted, at))
                .collect();
            if !expired.is_empty() {
                bin::purge(&expired)?;
            }
            policy.last = at;
            self.save(&cfg)?;
        }
        Ok(())
    }
    fn protect(&self, path: &Path) -> io::Result<()> {
        if self.config()?.protect {
            self.snapshot(path, "Before replace")?;
        }
        Ok(())
    }
}
pub fn before_replace(path: &Path) -> io::Result<()> {
    Home::new()?.protect(path)
}
#[cfg(test)]
mod tests;
