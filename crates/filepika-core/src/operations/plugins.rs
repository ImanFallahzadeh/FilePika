use super::*;
use rhai::{Engine, Scope};
use std::collections::HashSet;

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Report,
    Rename,
}
#[derive(Clone)]
pub struct Plugin {
    pub title: String,
    pub kind: Kind,
    script: String,
}
pub struct Item {
    pub path: PathBuf,
    pub folder: bool,
    pub bytes: Option<u64>,
}
pub struct Preview {
    pub lines: Vec<String>,
    pub jobs: Vec<Operation>,
}

pub fn bundled() -> Vec<Plugin> {
    vec![
        Plugin {
            title: "Summary · built-in".into(),
            kind: Kind::Report,
            script: include_str!("../../../../plugins/Summary.report.rhai").into(),
        },
        Plugin {
            title: "Numbered · built-in".into(),
            kind: Kind::Rename,
            script: include_str!("../../../../plugins/Numbered.rename.rhai").into(),
        },
    ]
}

// Read a bounded snapshot. Discovery never compiles or evaluates a script.
pub fn discover(dir: &Path) -> io::Result<Vec<Plugin>> {
    let mut found = Vec::new();
    if !dir.try_exists()? {
        return Ok(found);
    }
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let Some(file) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let (title, kind) = if let Some(name) = file.strip_suffix(".rename.rhai") {
            (name, Kind::Rename)
        } else if let Some(name) = file.strip_suffix(".report.rhai") {
            (name, Kind::Report)
        } else {
            continue;
        };
        if title.is_empty() || !entry.file_type()?.is_file() || !metadata(&entry.path())?.is_file()
        {
            continue;
        }
        if found.len() >= 64 {
            return Err(invalid("Up to 64 custom plugins supported."));
        }
        let mut script = String::new();
        fs::File::open(entry.path())?
            .take(16385)
            .read_to_string(&mut script)?;
        if script.len() > 16384 {
            return Err(invalid(&format!("{file} exceeds 16 KiB.")));
        }
        found.push(Plugin {
            title: title.into(),
            kind,
            script,
        });
    }
    found.sort_by(|a, b| a.title.cmp(&b.title));
    Ok(found)
}

impl Plugin {
    pub fn preview(&self, items: &[Item]) -> Result<Preview, String> {
        if items.is_empty() || items.len() > 1000 {
            return Err("Select 1–1000 local items.".into());
        }
        let mut engine = Engine::new();
        engine
            .set_max_operations(5000)
            .set_max_expr_depths(32, 16)
            .set_max_call_levels(8)
            .set_max_string_size(4096)
            .set_max_array_size(64)
            .set_max_map_size(16)
            .set_max_variables(16)
            .set_allow_looping(false)
            .set_allow_anonymous_fn(false)
            .disable_symbol("eval")
            .disable_symbol("print")
            .disable_symbol("debug");
        let ast = engine
            .compile_expression(&self.script)
            .map_err(|e| e.to_string())?;
        let mut preview = Preview {
            lines: vec![],
            jobs: vec![],
        };
        let mut seen = HashSet::new();
        for (i, item) in items.iter().enumerate() {
            let name = item
                .path
                .file_name()
                .and_then(|s| s.to_str())
                .ok_or("Non-Unicode filename")?;
            let mut scope = Scope::new();
            scope
                .push_constant("name", name.to_owned())
                .push_constant("index", (i + 1) as i64)
                .push_constant("folder", item.folder)
                .push_constant(
                    "bytes",
                    item.bytes.and_then(|n| i64::try_from(n).ok()).unwrap_or(-1),
                );
            let output = engine
                .eval_ast_with_scope::<String>(&mut scope, &ast)
                .map_err(|e| e.to_string())?;
            if output.len() > 4096 || output.chars().any(char::is_control) {
                return Err("Invalid plugin output.".into());
            }
            if self.kind == Kind::Report {
                preview.lines.push(output);
            } else {
                let target = rename_target(&item.path, &output).map_err(|e| e.to_string())?;
                if !seen.insert((item.path.parent(), output.to_lowercase())) {
                    return Err(format!("Duplicate destination: {output}"));
                }
                if target != item.path {
                    preview.lines.push(format!("{name} → {output}"));
                    preview.jobs.push(Operation::Rename {
                        source: item.path.clone(),
                        name: output,
                    });
                }
            }
        }
        if preview.lines.is_empty() {
            return Err("No changes.".into());
        }
        Ok(preview)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn item() -> Item {
        Item {
            path: "Example.txt".into(),
            folder: false,
            bytes: Some(31),
        }
    }
    #[test]
    fn bundled_reports_and_rename_are_preview_only() {
        let plugins = bundled();
        let report = plugins[0].preview(&[item()]).unwrap();
        assert_eq!(report.lines, ["Example.txt (31 bytes)"]);
        assert!(report.jobs.is_empty());
        let rename = plugins[1].preview(&[item()]).unwrap();
        assert!(matches!(&rename.jobs[0],Operation::Rename{name,..} if name=="1-Example.txt"));
    }
    #[test]
    fn custom_discovery_and_invalid_outputs() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("Prefix.rename.rhai"), r#""new-" + name"#).unwrap();
        fs::write(dir.path().join("unknown.rhai"), "name").unwrap();
        let mut plugins = discover(dir.path()).unwrap();
        assert_eq!(plugins.len(), 1);
        let mut p = plugins.pop().unwrap();
        assert_eq!(
            p.preview(&[item()]).unwrap().lines,
            ["Example.txt → new-Example.txt"]
        );
        for script in [
            r#""../bad""#,
            r#"eval("name")"#,
            "loop {}",
            "path",
            "read_file(name)",
            r#""same""#,
        ] {
            p.script = script.into();
            assert!(p.preview(&[item(), item()]).is_err(), "{script}");
        }
    }
}
