use super::{Query, walk_filtered};
pub mod content;
pub mod live;
use crate::{Entry, operations::Control};
use rusqlite::{Connection, OpenFlags, params};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, UNIX_EPOCH},
};

pub const LIMIT: usize = 200;

#[derive(Debug)]
pub struct Hit {
    pub snippet: Option<String>,
    pub path: PathBuf,
    pub folder: bool,
    pub size: Option<u64>,
}

#[derive(Debug)]
pub struct Results {
    pub hits: Vec<Hit>,
    pub indexed: usize,
    pub skipped: usize,
    pub roots: Vec<PathBuf>,
}

fn writer(file: &Path) -> Result<Connection, String> {
    let dir = file.parent().ok_or("Invalid index path")?;
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let db = Connection::open(file).map_err(|e| e.to_string())?;
    db.execute_batch(
        "PRAGMA journal_mode=WAL;
        CREATE TABLE IF NOT EXISTS info(scope TEXT, indexed INTEGER, skipped INTEGER);
        CREATE TABLE IF NOT EXISTS paths(path TEXT PRIMARY KEY, id INTEGER NOT NULL) WITHOUT ROWID;
        CREATE VIRTUAL TABLE IF NOT EXISTS files USING fts5(
          name, path UNINDEXED, folder UNINDEXED, bytes UNINDEXED, modified UNINDEXED,
          tokenize='trigram case_sensitive 1'
        );",
    )
    .map_err(|e| e.to_string())?;
    Ok(db)
}

pub fn clear(file: &Path) -> Result<(), String> {
    if !file.exists() {
        return Ok(());
    }
    let db = writer(file)?;
    db.execute_batch(
        "BEGIN IMMEDIATE;
        DELETE FROM paths;
        DELETE FROM files;
        DELETE FROM info;
        COMMIT;
        VACUUM;
        PRAGMA wal_checkpoint(TRUNCATE);",
    )
    .map_err(|e| e.to_string())
}

fn allowed(path: &Path, file: &Path, roots: &[PathBuf]) -> bool {
    #[cfg(unix)]
    if [
        "/proc",
        "/dev",
        "/sys",
        "/run",
        "/mnt",
        "/media",
        "/Volumes",
        "/System/Volumes",
    ]
    .iter()
    .any(|p| path == Path::new(p))
    {
        return false;
    }
    !roots.iter().any(|r| r == path) && Some(path) != file.parent()
}

// Readers keep the previous complete snapshot until the new scan commits.
pub fn rebuild(
    file: &Path,
    roots: &[PathBuf],
    control: &Control,
    mut progress: impl FnMut(usize),
) -> Result<usize, String> {
    if roots.is_empty() {
        return Err("No local drives available".into());
    }
    let mut db = writer(file)?;
    let tx = db
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    tx.execute("DELETE FROM files", [])
        .map_err(|e| e.to_string())?;
    tx.execute("DELETE FROM paths", [])
        .map_err(|e| e.to_string())?;
    let mut indexed = 0;
    let mut skipped = 0;
    let mut failure = None;
    {
        let mut insert = tx
            .prepare("INSERT INTO files VALUES (?,?,?,?,?)")
            .map_err(|e| e.to_string())?;
        for root in roots {
            if !root.is_absolute() || !root.is_dir() {
                return Err(format!("Unavailable folder: {}", root.display()));
            }
            let totals = walk_filtered(
                root,
                false,
                || control.cancelled(),
                |path| allowed(path, file, roots),
                |entry| {
                    let Some(path) = entry.path.to_str() else {
                        skipped += 1;
                        return true;
                    };
                    let modified = entry
                        .modified
                        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                        .map(|d| d.as_secs());
                    if let Err(e) =
                        insert.execute(params![entry.key, path, entry.folder, entry.size, modified])
                    {
                        failure = Some(e.to_string());
                        return false;
                    }
                    indexed += 1;
                    if indexed % 2048 == 0 {
                        progress(indexed);
                    }
                    true
                },
            );
            skipped += totals.skipped;
            if let Some(error) = failure {
                return Err(error);
            }
            if control.cancelled() {
                return Err("Indexing cancelled".into());
            }
        }
    }
    tx.execute("INSERT INTO paths SELECT path,rowid FROM files", [])
        .map_err(|e| e.to_string())?;
    if control.cancelled() {
        return Err("Indexing cancelled".into());
    }
    let scope = serde_json::to_string(roots).map_err(|e| e.to_string())?;
    tx.execute("DELETE FROM info", [])
        .map_err(|e| e.to_string())?;
    tx.execute(
        "INSERT INTO info VALUES(?,?,?)",
        params![scope, indexed, skipped],
    )
    .map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(indexed)
}

pub fn find(file: &Path, text: &str, control: Arc<Control>) -> Result<Results, String> {
    find_tagged(file, text, control, &Default::default())
}

pub fn find_tagged(
    file: &Path,
    text: &str,
    control: Arc<Control>,
    tags: &std::collections::HashMap<String, std::collections::HashSet<PathBuf>>,
) -> Result<Results, String> {
    let mut required = Vec::new();
    let mut terms = Vec::new();
    let mut paths = Vec::new();
    for part in text.split_whitespace() {
        let word = part.to_lowercase();
        if let Some(tag) = word.strip_prefix("tag:") {
            if tag.is_empty() {
                return Err("Try tag:work".into());
            }
            required.push(tags.get(tag));
        } else if let Some(path) = word.strip_prefix("path:") {
            if path.is_empty() {
                return Err("Try path:documents".into());
            }
            paths.push(path.replace('\\', "/"));
        } else {
            terms.push(word);
        }
    }
    let query = Query::parse(&terms.join(" "))?;
    let mut result = Results {
        hits: Vec::new(),
        indexed: 0,
        skipped: 0,
        roots: Vec::new(),
    };
    if !file.exists() {
        return Ok(result);
    }
    let mut db = Connection::open_with_flags(file, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| e.to_string())?;
    db.progress_handler(1000, Some(move || control.cancelled()));
    let tx = db.transaction().map_err(|e| e.to_string())?;
    use rusqlite::OptionalExtension;
    let scope = tx
        .query_row("SELECT scope,indexed,skipped FROM info", [], |row| {
            result.indexed = row.get(1)?;
            result.skipped = row.get(2)?;
            row.get::<_, String>(0)
        })
        .optional()
        .map_err(|e| e.to_string())?;
    if let Some(scope) = scope {
        result.roots = serde_json::from_str(&scope).map_err(|e| e.to_string())?;
    }
    if text.trim().is_empty() || result.indexed == 0 {
        return Ok(result);
    }
    let mut expression = query
        .words
        .iter()
        .filter(|w| w.chars().count() >= 3)
        .map(|w| format!("\"{}\"", w.replace('"', "\"\"")))
        .collect::<Vec<_>>()
        .join(" AND ");
    // Use the same trigram index for extension-only searches.
    if !query.extensions.is_empty() && query.extensions.iter().all(|ext| ext.chars().count() >= 2) {
        if !expression.is_empty() {
            expression.push_str(" AND ");
        }
        expression.push('(');
        expression.push_str(
            &query
                .extensions
                .iter()
                .map(|ext| format!("\".{}\"", ext.replace('"', "\"\"")))
                .collect::<Vec<_>>()
                .join(" OR "),
        );
        expression.push(')');
    }
    // Drive tag searches from the smallest set of paths, using the same
    // primary-key lookup as the live indexer instead of scanning all files.
    if required.iter().any(Option::is_none) {
        return Ok(result);
    }
    let candidates = required
        .iter()
        .flatten()
        .min_by_key(|set| set.len())
        .map(serde_json::to_string)
        .transpose()
        .map_err(|e| e.to_string())?;
    let sql = if candidates.is_some() {
        "SELECT f.name,f.path,f.folder,f.bytes,f.modified
         FROM json_each(?1) AS tag
         CROSS JOIN paths AS p ON p.path=tag.value
         CROSS JOIN files AS f ON f.rowid=p.id"
    } else if expression.is_empty() {
        "SELECT name,path,folder,bytes,modified FROM files WHERE instr(name,?1)>0"
    } else {
        "SELECT name,path,folder,bytes,modified FROM files WHERE files MATCH ?1"
    };
    let key = if let Some(json) = &candidates {
        json.as_str()
    } else if expression.is_empty() {
        query.words.first().map_or("", String::as_str)
    } else {
        &expression
    };
    let mut stmt = tx.prepare(sql).map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([key], |r| {
            let path = PathBuf::from(r.get::<_, String>(1)?);
            let modified = r
                .get::<_, Option<u64>>(4)?
                .and_then(|v| UNIX_EPOCH.checked_add(Duration::from_secs(v)));
            Ok(Entry {
                key: r.get(0)?,
                name: String::new(),
                path,
                folder: r.get(2)?,
                size: r.get(3)?,
                modified,
                hidden: false,
            })
        })
        .map_err(|e| e.to_string())?;
    for row in rows {
        let e = row.map_err(|e| e.to_string())?;
        if !required
            .iter()
            .all(|set| set.is_some_and(|paths| paths.contains(&e.path)))
            || !query.matches(&e)
        {
            continue;
        }
        if !paths.is_empty() {
            let path = e.path.to_string_lossy().to_lowercase().replace('\\', "/");
            if !paths.iter().all(|p| path.contains(p)) {
                continue;
            }
        }
        result.hits.push(Hit {
            snippet: None,
            path: e.path,
            folder: e.folder,
            size: e.size,
        });
        if result.hits.len() == LIMIT {
            break;
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tags_apply_before_limit_and_intersect() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("Docs");
        let file = tmp.path().join("cache/files.db");
        fs::create_dir(&root).unwrap();
        for i in 0..=LIMIT {
            fs::write(root.join(format!("{i}.txt")), "").unwrap();
        }
        rebuild(
            &file,
            std::slice::from_ref(&root),
            &Control::default(),
            |_| {},
        )
        .unwrap();
        let first = find(&file, "ext:txt", Arc::default()).unwrap();
        let path = (0..=LIMIT)
            .map(|i| root.join(format!("{i}.txt")))
            .find(|path| !first.hits.iter().any(|h| &h.path == path))
            .unwrap();
        let tags = [
            ("work".into(), [path.clone()].into()),
            ("red".into(), [path.clone()].into()),
        ]
        .into();
        let hits = |q| find_tagged(&file, q, Arc::default(), &tags).unwrap().hits;
        assert_eq!(hits("tag:WORK tag:red ext:txt")[0].path, path);
        assert!(hits("tag:work tag:other").is_empty());
        assert!(hits("tag:red ext:png").is_empty());
    }

    #[test]
    fn instant_index_filters_and_rollback() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("cache/files.db");
        let root = temp.path().join("Docs");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("Résumé-ONE.txt"), "hello").unwrap();
        fs::write(root.join(".secret"), "").unwrap();
        fs::create_dir(root.join("notes")).unwrap();
        let roots = [root.clone()];
        assert_eq!(
            rebuild(&file, &roots, &Control::default(), |_| {}).unwrap(),
            2
        );
        let search = |s| find(&file, s, Arc::default()).unwrap().hits;
        assert_eq!(search("SUMÉ one ext:txt path:docs size:>4").len(), 1);
        assert_eq!(search("ext:txt,pdf after:2000-01-01").len(), 1);
        assert!(search("ext:txt before:2000-01-01").is_empty());
        assert!(search("rés size:<5").is_empty());
        assert!(search("secret").is_empty());
        assert!(search("no")[0].folder);
        assert!(search("a\"b").is_empty());
        fs::remove_dir(root.join("notes")).unwrap();
        let stop = Control::default();
        stop.cancel();
        assert!(rebuild(&file, &roots, &stop, |_| {}).is_err());
        assert_eq!(search("notes").len(), 1);
        rebuild(&file, &roots, &Control::default(), |_| {}).unwrap();
        assert!(search("notes").is_empty());
        clear(&file).unwrap();
        assert!(search("txt").is_empty());
    }
}
