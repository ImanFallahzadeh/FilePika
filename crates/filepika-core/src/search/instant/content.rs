//! An explicit, folder-scoped index. Never enable content extraction during a name scan.
use super::{Hit, LIMIT, Results, allowed, walk_filtered};
use crate::{operations::Control, search::is_link};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use std::{
    fs,
    path::Path,
    sync::Arc,
    time::{Duration, UNIX_EPOCH},
};

fn normalize(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '\u{064a}' | '\u{0649}' => '\u{06cc}',
            '\u{0643}' => '\u{06a9}',
            '\u{200c}' | '\u{200d}' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect()
}
fn writer(file: &Path) -> Result<Connection, String> {
    fs::create_dir_all(file.parent().ok_or("Missing cache directory")?)
        .map_err(|e| e.to_string())?;
    let db = Connection::open(file).map_err(|e| e.to_string())?;
    db.execute_batch(
        "PRAGMA journal_mode=WAL; PRAGMA secure_delete=ON;
    CREATE TABLE IF NOT EXISTS scope(root TEXT, skipped INTEGER);
    CREATE TABLE IF NOT EXISTS docs(path TEXT UNIQUE, bytes INTEGER, stamp TEXT);
    CREATE VIRTUAL TABLE IF NOT EXISTS body USING fts5(words,tokenize='unicode61');
    INSERT INTO body(body,rank) VALUES('secure-delete',1);",
    )
    .map_err(|e| e.to_string())?;
    Ok(db)
}
pub fn clear(file: &Path) -> Result<(), String> {
    if !file.exists() {
        return Ok(());
    }
    writer(file)?.execute_batch("BEGIN IMMEDIATE; DELETE FROM scope; DELETE FROM docs; DELETE FROM body; COMMIT; PRAGMA wal_checkpoint(TRUNCATE);").map_err(|e|e.to_string())
}

pub fn rebuild(
    file: &Path,
    root: &Path,
    control: &Control,
    mut progress: impl FnMut(usize),
    mut extract: impl FnMut(&Path) -> Option<String>,
) -> Result<(), String> {
    let meta = fs::symlink_metadata(root).map_err(|e| e.to_string())?;
    if !root.is_absolute()
        || !meta.is_dir()
        || is_link(&meta)
        || file.parent().is_some_and(|p| root.starts_with(p))
    {
        return Err("Choose a local folder outside the search cache.".into());
    }
    let scope = root.to_str().ok_or("Unsupported folder name")?;
    let mut db = writer(file)?;
    let tx = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    tx.execute_batch("CREATE TEMP TABLE keep(id INTEGER PRIMARY KEY);")
        .map_err(|e| e.to_string())?;
    let mut skipped = 0;
    let mut n = 0;
    let mut failure = None;
    let totals = walk_filtered(
        root,
        false,
        || control.cancelled(),
        |p| allowed(p, file, &[]),
        |entry| {
            if entry.folder {
                return true;
            }
            let Some(path) = entry.path.to_str() else {
                skipped += 1;
                return true;
            };
            let stamp = entry
                .modified
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|t| t.as_nanos().to_string());
            let mut index = || -> rusqlite::Result<()> {
                let old = tx
                    .query_row(
                        "SELECT rowid FROM docs WHERE path=? AND bytes=? AND stamp=?",
                        params![path, entry.size, stamp],
                        |r| r.get::<_, i64>(0),
                    )
                    .optional()?;
                let id = if let Some(id) = old {
                    id
                } else {
                    let Some(words) = extract(&entry.path).filter(|s| !s.trim().is_empty()) else {
                        skipped += 1;
                        return Ok(());
                    };
                    tx.execute("INSERT INTO docs VALUES(?,?,?) ON CONFLICT(path) DO UPDATE SET bytes=excluded.bytes,stamp=excluded.stamp",params![path,entry.size,stamp])?;
                    let id = tx.query_row("SELECT rowid FROM docs WHERE path=?", [path], |r| {
                        r.get::<_, i64>(0)
                    })?;
                    tx.execute(
                        "INSERT OR REPLACE INTO body(rowid,words) VALUES(?,?)",
                        params![id, normalize(&words)],
                    )?;
                    id
                };
                tx.execute("INSERT INTO keep VALUES(?)", [id])?;
                n += 1;
                progress(n);
                Ok(())
            };
            failure = index().err();
            failure.is_none()
        },
    );
    if control.cancelled() {
        return Err("Content indexing cancelled".into());
    }
    if let Some(e) = failure {
        return Err(e.to_string());
    }
    tx.execute_batch(
        "DELETE FROM body WHERE rowid NOT IN (SELECT id FROM keep);
    DELETE FROM docs WHERE rowid NOT IN (SELECT id FROM keep); DELETE FROM scope;",
    )
    .map_err(|e| e.to_string())?;
    tx.execute(
        "INSERT INTO scope VALUES(?,?)",
        params![scope, skipped + totals.skipped],
    )
    .map_err(|e| e.to_string())?;
    if control.cancelled() {
        return Err("Content indexing cancelled".into());
    }
    tx.commit().map_err(|e| e.to_string())
}

pub fn find(file: &Path, text: &str, cancel: Arc<Control>) -> Result<Results, String> {
    let mut out = Results {
        hits: vec![],
        indexed: 0,
        skipped: 0,
        roots: vec![],
    };
    if !file.exists() {
        return Ok(out);
    }
    let db = Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| e.to_string())?;
    db.busy_timeout(Duration::from_secs(1))
        .map_err(|e| e.to_string())?;
    db.progress_handler(1000, Some(move || cancel.cancelled()));
    let tx = db.unchecked_transaction().map_err(|e| e.to_string())?;
    let Some((root, n, skipped)) = tx
        .query_row(
            "SELECT root,(SELECT count(*) FROM docs),skipped FROM scope",
            [],
            |r| Ok((r.get::<_, String>(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()
        .map_err(|e| e.to_string())?
    else {
        return Ok(out);
    };
    out.roots.push(root.into());
    out.indexed = n;
    out.skipped = skipped;
    let query = normalize(text)
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .take(32)
        .map(|w| format!("\"{w}\"*"))
        .collect::<Vec<_>>()
        .join(" AND ");
    if query.is_empty() {
        return Ok(out);
    }
    let mut stmt = tx
        .prepare(
            "SELECT path,bytes,substr(snippet(body,0,char(1),char(2),' … ',18),1,512)
    FROM body JOIN docs ON docs.rowid=body.rowid WHERE body MATCH ? ORDER BY rank LIMIT ?",
        )
        .map_err(|e| e.to_string())?;
    let hits = stmt
        .query_map(params![query, LIMIT], |r| {
            Ok(Hit {
                path: r.get::<_, String>(0)?.into(),
                size: r.get(1)?,
                folder: false,
                snippet: Some(r.get(2)?),
            })
        })
        .map_err(|e| e.to_string())?;
    for hit in hits {
        out.hits.push(hit.map_err(|e| e.to_string())?)
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn content_refresh_is_incremental_and_atomic() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("cache/body.db");
        let doc = tmp.path().join("a.txt");
        fs::write(&doc, "Hello \u{0643}\u{064a} apple").unwrap();
        let find = |s| find(&file, s, Arc::default()).unwrap();
        let read = |p: &Path| fs::read_to_string(p).ok();
        rebuild(&file, tmp.path(), &Control::default(), |_| {}, read).unwrap();
        let r = find("HEL \u{06a9}\u{06cc}");
        assert_eq!(r.hits.len(), 1);
        assert!(r.hits[0].snippet.as_ref().unwrap().contains('\x01'));
        assert_eq!(find("\"***").hits.len(), 0);
        rebuild(
            &file,
            tmp.path(),
            &Control::default(),
            |_| {},
            |_| panic!("unchanged"),
        )
        .unwrap();
        fs::write(&doc, "changed").unwrap();
        let c = Control::default();
        assert!(rebuild(&file, tmp.path(), &c, |_| c.cancel(), read).is_err());
        assert_eq!(find("apple").hits.len(), 1);
        rebuild(&file, tmp.path(), &Control::default(), |_| {}, read).unwrap();
        assert_eq!(find("apple").hits.len(), 0);
        assert_eq!(find("changed").hits.len(), 1);
        fs::remove_file(doc).unwrap();
        rebuild(&file, tmp.path(), &Control::default(), |_| {}, read).unwrap();
        assert_eq!(find("changed").indexed, 0);
        clear(&file).unwrap();
        assert!(find("test").roots.is_empty());
    }
}
