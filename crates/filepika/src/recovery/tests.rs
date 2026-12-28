use super::*;
fn home(path: &Path) -> Home {
    Home {
        root: path.join("config"),
        local: path.join("versions"),
    }
}

#[test]
fn manual_restore_never_overwrites_and_corruption_fails_closed() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    let h = home(dir);
    let file = dir.join("photo.jpg");
    fs::write(&file, b"old").unwrap();
    assert_eq!(h.snapshot(&file, "Manual").unwrap(), 1);
    assert_eq!(h.snapshot(&file, "Manual").unwrap(), 0);
    fs::write(&file, b"new").unwrap();
    assert_eq!(h.snapshot(&file, "Manual").unwrap(), 1);
    let (_, items, _) = h.list().unwrap();
    assert_eq!(items.len(), 2);
    let old = &items[1];
    let output = old.restore(None).unwrap();
    assert!(output.ends_with("photo (restored 1).jpg"));
    assert_eq!(fs::read(&output).unwrap(), b"old");
    assert_eq!(fs::read(&file).unwrap(), b"new");
    fs::write(old.payload(), b"bad").unwrap();
    assert!(old.restore(None).is_err());
    assert!(!dir.join("photo (restored 2).jpg").exists());
    old.remove().unwrap();
    assert_eq!(h.list().unwrap().1.len(), 1);
    fs::remove_file(&file).unwrap();
    assert_eq!(items[0].restore(None).unwrap(), file);
    assert_eq!(fs::read(file).unwrap(), b"new");
}

#[test]
fn recursive_schedule_restart_offline_and_reconnect() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    let src = dir.join("documents");
    let dst = dir.join("external");
    fs::create_dir_all(src.join("sub")).unwrap();
    fs::create_dir(&dst).unwrap();
    fs::write(src.join(".hidden"), b"hello").unwrap();
    fs::write(src.join("sub/note.txt"), b"one").unwrap();
    let h = home(dir);
    assert!(h.schedule(src.clone(), src.join("sub"), 5).is_err());
    assert!(!src.join("sub/FilePika Backups").exists());
    h.schedule(src.clone(), dst.clone(), 5).unwrap();
    let h = home(dir);
    h.run(None).unwrap();
    assert_eq!(h.list().unwrap().1.len(), 2);
    fs::write(src.join("sub/note.txt"), b"two").unwrap();
    h.run(None).unwrap();
    assert_eq!(h.list().unwrap().1.len(), 2);
    h.run(Some(&src)).unwrap();
    let (cfg, v, warnings) = h.list().unwrap();
    assert!(warnings.is_empty());
    assert_eq!(v.len(), 3);
    assert_eq!(cfg.plans[0].status, "1 new versions");
    assert_eq!(fs::read(v[0].payload()).unwrap(), b"two");
    let off = dir.join("offline");
    fs::rename(&dst, &off).unwrap();
    h.run(Some(&src)).unwrap();
    let (cfg, _, warnings) = h.list().unwrap();
    assert!(cfg.plans[0].status.starts_with("Failed"));
    assert!(!warnings.is_empty());
    assert!(!dst.exists());
    h.stop(&src).unwrap();
    assert!(h.config().unwrap().plans.is_empty());
    let fresh = home(&dir.join("fresh"));
    fresh.connect(off.join("FilePika Backups")).unwrap();
    let v = fresh.list().unwrap().1;
    assert_eq!(v.len(), 3);
    let copy = v[0].restore(Some(dir)).unwrap();
    assert_eq!(fs::read(copy).unwrap(), b"two");
}

#[test]
fn replace_protection_is_opt_in_and_fails_if_storage_busy() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    let h = home(dir);
    let file = dir.join("source");
    fs::write(&file, b"protected").unwrap();
    h.protect(&file).unwrap();
    assert!(!h.local.exists());
    h.toggle().unwrap();
    let lock = h.lock().unwrap();
    assert!(h.protect(&file).is_err());
    drop(lock);
    h.protect(&file).unwrap();
    fs::write(&file, b"replacement").unwrap();
    let v = h.list().unwrap().1;
    assert_eq!(v[0].reason, "Before replace");
    assert_eq!(fs::read(v[0].payload()).unwrap(), b"protected");
    h.toggle().unwrap();
    h.protect(&file).unwrap();
    assert_eq!(h.list().unwrap().1.len(), 1);
}
#[test]
fn broken_metadata_does_not_hide_other_versions() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    let h = home(dir);
    let path = dir.join("abc");
    fs::write(&path, "first").unwrap();
    h.snapshot(&path, "Manual").unwrap();
    fs::create_dir(h.local.join("version-damaged")).unwrap();
    let (_, versions, warnings) = h.list().unwrap();
    assert_eq!(versions.len(), 1);
    assert_eq!(warnings.len(), 1);
}
#[cfg(unix)]
#[test]
fn backups_do_not_follow_links() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    let h = home(dir);
    let path = dir.join("source");
    fs::create_dir(&path).unwrap();
    std::os::unix::fs::symlink(dir, path.join("loop")).unwrap();
    assert_eq!(h.snapshot(&path, "Manual").unwrap(), 0);
    assert!(h.snapshot(&path.join("loop"), "Manual").is_err());
}
#[cfg(not(target_os = "macos"))]
#[test]
#[ignore = "CI only: uses the native recycle bin with a unique temporary file"]
fn native_bin_roundtrip() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join(format!("filepika-test-{}.txt", now()));
    fs::write(&path, b"trash test").unwrap();
    trash::delete(&path).unwrap();
    let item = bin::list()
        .unwrap()
        .into_iter()
        .find(|i| {
            i.entry.name == path.file_name().unwrap()
                && i.entry.original_parent.file_name() == root.path().file_name()
        })
        .unwrap();
    assert!(item.preview().unwrap().contains("10 B"));
    fs::write(&path, b"keep").unwrap();
    assert!(item.restore(None).is_err());
    let dst = root.path().join("restored");
    fs::create_dir(&dst).unwrap();
    let new = item.restore(Some(dst)).unwrap();
    assert_eq!(fs::read(new).unwrap(), b"trash test");
    assert_eq!(fs::read(&path).unwrap(), b"keep");
    assert!(item.restore(None).is_err());
}

#[test]
fn auto_cleanup_only_includes_new_items_after_full_window() {
    let tmp = tempfile::tempdir().unwrap();
    let h = home(tmp.path());
    assert!(h.config().unwrap().cleanup.is_none());
    assert!(h.cleanup_after(1).is_err());
    for days in [30, 90] {
        h.cleanup_after(days).unwrap();
        let p = h.config().unwrap().cleanup.unwrap();
        let t = p.since + days * 86400;
        assert!(!p.eligible(-1, t));
        assert!(!p.eligible(p.since as i64, t));
        assert!(!p.eligible(p.since as i64 + 1, t));
        assert!(p.eligible(p.since as i64 + 1, t + 1));
    }
    h.cleanup_after(0).unwrap();
    assert!(h.config().unwrap().cleanup.is_none());
}
