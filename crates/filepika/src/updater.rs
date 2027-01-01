use renamore::rename_exclusive;
mod download;
pub use download::Progress;
use ring::signature::{ED25519, UnparsedPublicKey};
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};

pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
pub const RELEASES: &str = "https://github.com/ImanFallahzadeh/FilePika/releases/latest";
const API: &str = "https://api.github.com/repos/ImanFallahzadeh/FilePika/releases/latest";
const MAX_MANIFEST: u64 = 64 * 1024;
const PUBLIC_KEY: &[u8; 44] = include_bytes!("../../../packaging/update-public.der");
const DOWNLOADS: &str = "https://github.com/ImanFallahzadeh/FilePika/releases/download";

// The same executable ships standalone and inside MSIX. Package deployment
// owns updates whenever Windows has assigned the process a package identity.
pub fn packaged() -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::{
            Foundation::APPMODEL_ERROR_NO_PACKAGE,
            Storage::Packaging::Appx::GetCurrentPackageFullName,
        };
        static PACKAGED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *PACKAGED.get_or_init(|| {
            let mut length = 0;
            // SAFETY: A zero-length query needs only the writable length.
            unsafe {
                GetCurrentPackageFullName(&mut length, std::ptr::null_mut())
                    != APPMODEL_ERROR_NO_PACKAGE
            }
        })
    }
    #[cfg(not(windows))]
    false
}

pub fn official() -> bool {
    !packaged() && option_env!("FILEPIKA_RELEASE") == Some(CURRENT) && !cfg!(debug_assertions)
}

fn platform() -> io::Result<&'static str> {
    asset_for(env::consts::OS, env::consts::ARCH, cfg!(bundled_media))
}

fn asset_for(os: &str, arch: &str, media: bool) -> io::Result<&'static str> {
    match (os, arch, media) {
        ("windows", "x86_64", false) => Ok("FilePika-Windows-x64.exe"),
        ("windows", "x86_64", true) => Ok("FilePika-Windows-x64-Media.exe"),
        ("linux", "x86_64", false) => Ok("FilePika-Linux-x64.tar.gz"),
        ("linux", "x86_64", true) => Ok("FilePika-Linux-x64-Media.tar.gz"),
        ("macos", "aarch64", false) => Ok("FilePika-macOS-Apple-Silicon.zip"),
        ("macos", "aarch64", true) => Ok("FilePika-macOS-Apple-Silicon-Media.zip"),
        ("macos", "x86_64", false) => Ok("FilePika-macOS-Intel.zip"),
        ("macos", "x86_64", true) => Ok("FilePika-macOS-Intel-Media.zip"),
        _ => Err(io::Error::other("No release for this platform.")),
    }
}

#[test]
fn updates_keep_the_download_edition() {
    for (os, arch) in [
        ("windows", "x86_64"),
        ("linux", "x86_64"),
        ("macos", "aarch64"),
        ("macos", "x86_64"),
    ] {
        let standard = asset_for(os, arch, false).unwrap();
        let media = asset_for(os, arch, true).unwrap();
        assert!(!standard.contains("-Media"));
        assert_eq!(media.replace("-Media", ""), standard);
    }
}

#[derive(Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
#[cfg_attr(test, derive(serde::Serialize))]
struct Asset {
    name: String,
    size: u64,
    digest: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Update {
    pub version: Version,
    pub size: u64,
    digest: [u8; 32],
}

fn select(release: Release, current: &str, asset: &str) -> io::Result<Option<Update>> {
    if release.draft || release.prerelease {
        return Ok(None);
    }
    let version = Version::parse(release.tag_name.strip_prefix('v').unwrap_or(""))
        .map_err(io::Error::other)?;
    if !version.pre.is_empty()
        || !version.build.is_empty()
        || version <= Version::parse(current).map_err(io::Error::other)?
    {
        return Ok(None);
    }
    let package = release
        .assets
        .into_iter()
        .find(|a| a.name == asset)
        .ok_or_else(|| io::Error::other("Release missing this platform."))?;
    let digest = package
        .digest
        .and_then(|s| s.strip_prefix("sha256:").map(str::to_owned))
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(|| io::Error::other("Missing release SHA-256 digest."))?;
    if package.size == 0 {
        return Err(io::Error::other("Invalid download size."));
    }
    let mut expected = [0u8; 32];
    for (index, b) in expected.iter_mut().enumerate() {
        *b = u8::from_str_radix(&digest[2 * index..2 * index + 2], 16).map_err(io::Error::other)?;
    }
    Ok(Some(Update {
        version,
        size: package.size,
        digest: expected,
    }))
}

// Only the pinned key can authorize a version, file name, length and digest.
// GitHub metadata is used for discovery and must agree with the signed record.
fn authenticate(
    candidate: Update,
    asset: &str,
    manifest: &[u8],
    signature: &[u8],
    key: &[u8],
    current: &str,
) -> io::Result<Update> {
    let invalid =
        || io::Error::other("Invalid update signature or release metadata. Nothing installed.");
    if manifest.len() as u64 > MAX_MANIFEST || signature.len() != 64 {
        return Err(invalid());
    }
    UnparsedPublicKey::new(&ED25519, key)
        .verify(manifest, signature)
        .map_err(|_| invalid())?;
    let release: Release = serde_json::from_slice(manifest)?;
    if release.assets.iter().filter(|a| a.name == asset).count() != 1 {
        return Err(invalid());
    }
    let signed = select(release, current, asset)?.ok_or_else(invalid)?;
    if signed.version != candidate.version
        || signed.size != candidate.size
        || signed.digest != candidate.digest
    {
        return Err(invalid());
    }
    Ok(signed)
}

pub fn check() -> io::Result<Option<Update>> {
    if packaged() {
        return Err(io::Error::other(
            "Use the Microsoft Store to update FilePika.",
        ));
    }
    let asset = platform()?;
    let release = serde_json::from_slice(&download::metadata(API, 2 * 1024 * 1024)?)?;
    check_release(release, CURRENT, asset)
}

fn check_release(release: Release, current: &str, asset: &str) -> io::Result<Option<Update>> {
    let Some(update) = select(release, current, asset)? else {
        return Ok(None);
    };
    let url = format!("{DOWNLOADS}/v{}/FilePika-update.json", update.version);
    let manifest = download::metadata(&url, MAX_MANIFEST)?;
    let signature = download::metadata(&format!("{url}.sig"), 64)?;
    // Ed25519 SubjectPublicKeyInfo has a fixed 12-byte DER prefix.
    authenticate(
        update,
        asset,
        &manifest,
        &signature,
        &PUBLIC_KEY[12..],
        current,
    )
    .map(Some)
}

impl Update {
    fn verify_into(&self, input: impl Read, mut output: impl Write) -> io::Result<()> {
        // Stream exactly the signed byte count, then probe for trailing data.
        let mut reader = input.take(self.size);
        let mut hash = Sha256::new();
        let mut buf = vec![0; 128 * 1024];
        loop {
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hash.update(&buf[..n]);
            output.write_all(&buf[..n])?;
        }
        if reader.limit() != 0
            || reader.into_inner().read(&mut [0])? != 0
            || hash.finalize()[..] != self.digest
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "Download failed verification. Nothing installed.",
            ));
        }
        output.flush()
    }
}

#[cfg(target_os = "macos")]
fn install_path(exe: &Path) -> io::Result<PathBuf> {
    let bundle = exe
        .ancestors()
        .nth(3)
        .ok_or_else(|| io::Error::other("Open FilePika.app to update."))?;
    if bundle.extension().is_none_or(|v| v != "app")
        || exe != bundle.join("Contents/MacOS/filepika")
    {
        return Err(io::Error::other("Open FilePika.app to update."));
    }
    Ok(bundle.to_owned())
}

#[cfg(target_os = "macos")]
fn unpack(package: PathBuf, dir: &Path) -> io::Result<PathBuf> {
    use std::process::Command;
    let app = dir.join("FilePika.app");
    if !Command::new("/usr/bin/ditto")
        .args(["-x", "-k"])
        .arg(package)
        .arg(dir)
        .status()?
        .success()
        || !app.join("Contents/MacOS/filepika").is_file()
        || !Command::new("/usr/bin/codesign")
            .args(["--verify", "--strict"])
            .arg(&app)
            .status()?
            .success()
    {
        return Err(io::Error::other("Invalid macOS app bundle."));
    }
    Ok(app)
}

#[cfg(target_os = "linux")]
fn unpack(package: PathBuf, dir: &Path) -> io::Result<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(fs::File::open(package)?));
    let path = dir.join("filepika");
    for entry in archive.entries()? {
        let mut entry = entry?;
        if entry.path()?.as_ref() != Path::new("FilePika/filepika") {
            continue;
        }
        // The verified package digest covers the tar header and its exact length.
        if !entry.header().entry_type().is_file() || entry.size() == 0 {
            break;
        }
        let mut file = fs::File::create_new(&path)?;
        if io::copy(&mut entry, &mut file)? != entry.size() {
            break;
        }
        file.set_permissions(fs::Permissions::from_mode(0o755))?;
        file.sync_all()?;
        return Ok(path);
    }
    Err(io::Error::other("Missing Linux executable."))
}

pub struct Staged {
    _dir: tempfile::TempDir,
    target: PathBuf,
    incoming: PathBuf,
    backup: PathBuf,
}

pub fn stage(update: &Update, progress: impl Fn(Progress)) -> io::Result<Staged> {
    if !official() {
        return Err(io::Error::other(
            "Install updates from an official release.",
        ));
    }
    let target = env::current_exe()?;
    #[cfg(target_os = "macos")]
    let target = install_path(&target)?;
    let parent = target
        .parent()
        .ok_or_else(|| io::Error::other("Invalid installation path."))?;
    let mut name = target.file_name().unwrap().to_owned();
    name.push(format!(".v{CURRENT}.bak"));
    let backup = parent.join(name);
    if backup.try_exists()? {
        return Err(io::Error::other(
            "Previous backup exists. Move it before updating.",
        ));
    }
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    let dir = builder.prefix(".filepika-update-").tempdir_in(parent)?;
    let cache = dirs::cache_dir()
        .ok_or_else(|| io::Error::other("No update cache directory."))?
        .join("FilePika")
        .join("Updates");
    let incoming = update.download(dir.path(), &cache, progress)?;
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    let incoming = unpack(incoming, dir.path())?;
    Ok(Staged {
        _dir: dir,
        target,
        incoming,
        backup,
    })
}

impl Staged {
    // Commit on the UI thread so closing the window cannot interrupt the swap.
    pub fn install(self) -> io::Result<()> {
        rename_exclusive(&self.target, &self.backup)?;
        if let Err(e) = rename_exclusive(&self.incoming, &self.target) {
            if rename_exclusive(&self.backup, &self.target).is_err() {
                return Err(io::Error::other(format!(
                    "Recover the original at {}",
                    self.backup.display()
                )));
            }
            return Err(e);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str) -> Release {
        Release {
            tag_name: tag.into(),
            draft: false,
            prerelease: false,
            assets: vec![Asset {
                name: "file".into(),
                size: 3,
                digest: Some(
                    "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
                        .into(),
                ),
            }],
        }
    }

    #[test]
    fn only_newer_stable_matching_releases_are_eligible() {
        for tag in ["v0.2.2", "v0.2.1", "v0.3.0-beta.1", "v0.3.0+local"] {
            assert!(select(release(tag), "0.2.2", "file").unwrap().is_none());
        }
        let mut r = release("v0.2.10");
        r.draft = true;
        assert!(select(r, "0.2.2", "file").unwrap().is_none());
        let mut r = release("v0.2.10");
        r.assets[0].digest = None;
        assert!(select(r, "0.2.2", "file").is_err());
        assert!(select(release("v0.2.10"), "0.2.2", "other").is_err());
        assert!(
            select(release("v0.2.10"), "0.2.2", "file")
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn large_packages_keep_exact_signed_lengths() {
        use ring::signature::{Ed25519KeyPair, KeyPair};
        let key = Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap();
        let mut r = release("v1.0.0");
        r.assets[0].size = 0;
        assert!(select(r, "0.2.0", "file").is_err());
        for (os, arch) in [
            ("windows", "x86_64"),
            ("linux", "x86_64"),
            ("macos", "x86_64"),
            ("macos", "aarch64"),
        ] {
            for media in [false, true] {
                let name = asset_for(os, arch, media).unwrap();
                for size in [256 * 1024 * 1024 + 1, u32::MAX as u64 + 1, u64::MAX] {
                    let mut r = release("v1.0.0");
                    r.assets[0].name = name.into();
                    r.assets[0].size = size;
                    let bytes = serde_json::to_vec(&r).unwrap();
                    let candidate = select(r, "0.2.0", name).unwrap().unwrap();
                    let signed = authenticate(
                        candidate,
                        name,
                        &bytes,
                        key.sign(&bytes).as_ref(),
                        key.public_key().as_ref(),
                        "0.2.0",
                    )
                    .unwrap();
                    assert_eq!(signed.size, size);
                    assert!(signed.verify_into(&b"abc"[..], io::sink()).is_err());
                }
            }
        }
    }

    #[test]
    fn requires_a_trusted_signature_and_matching_metadata() {
        use ring::signature::{Ed25519KeyPair, KeyPair};
        let key = Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap();
        let public = key.public_key().as_ref();
        let candidate = select(release("v1.0.0"), "0.2.0", "file").unwrap().unwrap();
        let verify = |data: &[u8], sig: &[u8], pk: &[u8]| {
            authenticate(candidate.clone(), "file", data, sig, pk, "0.2.0")
        };
        let data = serde_json::to_vec(&release("v1.0.0")).unwrap();
        let sig = key.sign(&data);
        verify(&data, sig.as_ref(), public).unwrap();
        assert!(verify(&data, sig.as_ref(), &PUBLIC_KEY[12..]).is_err());
        assert!(verify(&data, &[], public).is_err());
        assert!(verify(&data, &[0; 64], public).is_err());
        let mut tampered = data.clone();
        tampered.push(b' ');
        assert!(verify(&tampered, sig.as_ref(), public).is_err());
        for change in 0..6 {
            let mut r = release("v1.0.0");
            match change {
                0 => r.tag_name = "v0.9.0".into(),
                1 => r.assets[0].name = "file-Media".into(),
                2 => r.assets[0].size += 1,
                3 => r.assets[0].digest = Some(format!("sha256:{}", "00".repeat(32))),
                4 => r.assets.extend(release("v1.0.0").assets),
                _ => r.tag_name = "v0.1.0".into(),
            }
            let bytes = serde_json::to_vec(&r).unwrap();
            assert!(verify(&bytes, key.sign(&bytes).as_ref(), public).is_err());
        }
    }

    #[test]
    #[ignore = "Requires Node.js for the release signer"]
    fn release_signer_matches_desktop_verifier() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(
            root.join("sign-update.mjs"),
            include_bytes!("../../../packaging/sign-update.mjs"),
        )
        .unwrap();
        let mut assets = vec![];
        for (os, arch) in [
            ("windows", "x86_64"),
            ("macos", "x86_64"),
            ("macos", "aarch64"),
            ("linux", "x86_64"),
        ] {
            for media in [false, true] {
                let name = asset_for(os, arch, media).unwrap();
                fs::write(root.join(name), b"abc").unwrap();
                if os == "windows" {
                    fs::write(root.join(name.replace(".exe", "-Setup.exe")), b"abc").unwrap();
                }
                assets.push(name);
            }
        }
        // Exercise the real Node signer with an asset just beyond the old cap.
        let large = platform().unwrap();
        let length = 256 * 1024 * 1024 + 1;
        fs::File::create(root.join(large))
            .unwrap()
            .set_len(length)
            .unwrap();
        let status = std::process::Command::new("node").current_dir(root)
            .args(["--input-type=module", "-e", r#"
                import { generateKeyPairSync } from 'node:crypto';
                import { writeFileSync } from 'node:fs';
                const {privateKey,publicKey} = generateKeyPairSync('ed25519');
                writeFileSync('update-public.der', publicKey.export({type:'spki',format:'der'}));
                process.env.FILEPIKA_UPDATE_KEY = privateKey.export({type:'pkcs8',format:'pem'}).trim();
                process.argv = ['node','sign-update.mjs','.','v1.0.0'];
                await import('./sign-update.mjs');
            "#]).status().unwrap();
        assert!(status.success());
        let data = fs::read(root.join("FilePika-update.json")).unwrap();
        let signature = fs::read(root.join("FilePika-update.json.sig")).unwrap();
        let key = fs::read(root.join("update-public.der")).unwrap();
        for name in assets {
            let mut r = release("v1.0.0");
            r.assets[0].name = name.into();
            if name == large {
                r.assets[0].size = length;
                r.assets[0].digest = Some(
                    "sha256:da6ce8755151acd05195db67ebce3ee0fb5f4012e71e821cc5750f3304eaf41e"
                        .into(),
                );
            }
            let candidate = select(r, "0.2.0", name).unwrap().unwrap();
            let verified =
                authenticate(candidate, name, &data, &signature, &key[12..], "0.2.0").unwrap();
            verified
                .verify_into(fs::File::open(root.join(name)).unwrap(), io::sink())
                .unwrap();
        }
    }

    #[test]
    fn rejects_corrupt_truncated_and_oversized_downloads() {
        let update = select(release("v1.0.0"), "0.2.0", "file").unwrap().unwrap();
        update.verify_into("abc".as_bytes(), io::sink()).unwrap();
        for input in ["ab", "abcd", "abd"] {
            assert!(update.verify_into(input.as_bytes(), io::sink()).is_err());
        }
    }

    #[test]
    fn preserves_original_on_failure_and_keeps_backup_on_success() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("app");
        let backup = tmp.path().join("app.bak");
        fs::write(&target, "old").unwrap();
        let package = || {
            let dir = tempfile::tempdir_in(tmp.path()).unwrap();
            Staged {
                incoming: dir.path().join("new"),
                target: target.clone(),
                backup: backup.clone(),
                _dir: dir,
            }
        };
        assert!(package().install().is_err());
        assert_eq!(fs::read(&target).unwrap(), b"old");
        let good = package();
        fs::write(&good.incoming, "new").unwrap();
        good.install().unwrap();
        assert_eq!(fs::read(&backup).unwrap(), b"old");
        assert_eq!(fs::read(&target).unwrap(), b"new");
        assert!(package().install().is_err());
        assert_eq!(fs::read(&backup).unwrap(), b"old");
    }

    #[test]
    #[cfg(windows)]
    fn can_update_while_windows_executable_is_running() {
        // Run a disposable copy of this test binary, never the installed app.
        use std::{process::Command, thread};
        if env::var_os("FILEPIKA_SWAP_TEST_CHILD").is_some() {
            fs::write("ready", b"").unwrap();
            for _ in 0..200 {
                if Path::new("done").exists() {
                    return;
                }
                thread::sleep(Duration::from_millis(50));
            }
            panic!("Timed out waiting for replacement");
        }
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let target = root.join("test.exe");
        let backup = root.join("previous.bak");
        fs::copy(env::current_exe().unwrap(), &target).unwrap();
        let mut process = Command::new(&target)
            .current_dir(root)
            .env("FILEPIKA_SWAP_TEST_CHILD", "1")
            .args([
                "--exact",
                "updater::tests::can_update_while_windows_executable_is_running",
            ])
            .spawn()
            .unwrap();
        for _ in 0..200 {
            if root.join("ready").exists() {
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }
        assert!(root.join("ready").exists());
        let dir = tempfile::tempdir_in(root).unwrap();
        let incoming = dir.path().join("new.exe");
        fs::write(&incoming, b"updated").unwrap();
        let result = Staged {
            _dir: dir,
            target: target.clone(),
            incoming,
            backup: backup.clone(),
        }
        .install();
        fs::write(root.join("done"), b"").unwrap();
        assert!(process.wait().unwrap().success());
        result.unwrap();
        assert!(backup.exists());
        assert_eq!(fs::read(target).unwrap(), b"updated");
    }

    #[test]
    #[ignore = "Downloads the current public release without installing it"]
    fn verify_live_release() {
        let r = serde_json::from_slice(&download::metadata(API, 2 * 1024 * 1024).unwrap()).unwrap();
        let update = check_release(r, "0.0.0", platform().unwrap())
            .unwrap()
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let file = update
            .download(dir.path(), &dir.path().join("cache"), |p| println!("{p:?}"))
            .unwrap();
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        unpack(file, dir.path()).unwrap();
        #[cfg(windows)]
        assert!(fs::read(file).unwrap().starts_with(b"MZ"));
        println!("Verified {} v{}", platform().unwrap(), update.version);
    }
}
