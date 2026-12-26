mod tool;
use std::{
    collections::HashMap,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::Stdio,
};
pub use tool::Tool;

type Result<T> = std::result::Result<T, String>;
const MAX: u64 = 4 * 1024 * 1024;
#[derive(Clone, Debug)]
pub struct Change {
    pub path: String,
    pub index: char,
    pub work: char,
}
impl Change {
    pub fn staged(&self) -> bool {
        !matches!(self.index, ' ' | '?' | '!')
    }
    pub fn label(&self) -> &'static str {
        match (self.index, self.work) {
            ('?', _) => "New",
            ('!', _) => "Ignored",
            ('U', _) | (_, 'U') | ('A', 'A') | ('D', 'D') => "Conflict",
            (_, 'D') | ('D', _) => "Deleted",
            (' ', _) => "Modified",
            (_, ' ') => "Staged",
            _ => "Mixed",
        }
    }
}
#[derive(Default)]
pub struct State {
    pub branch: String,
    pub identity: String,
    pub changes: Vec<Change>,
    pub branches: Vec<String>,
    pub stashes: Vec<String>,
    pub history: Vec<String>,
    pub tracked: bool,
}
impl State {
    pub fn badges(&self, root: &Path) -> HashMap<PathBuf, &'static str> {
        let mut map = HashMap::new();
        for change in &self.changes {
            let path = root.join(change.path.trim_end_matches('/'));
            for dir in path.ancestors().skip(1).take_while(|p| *p != root) {
                map.entry(dir.to_owned()).or_insert("Changed");
            }
            map.insert(path, change.label());
        }
        map
    }
}

#[derive(Clone)]
pub struct Repo {
    pub root: PathBuf,
    pub tool: Tool,
}
impl Repo {
    pub fn find(path: &Path, tool: Tool) -> Option<Self> {
        let root = path
            .ancestors()
            .find(|p| p.join(".git").exists())?
            .to_owned();
        Some(Self { root, tool })
    }

    fn run(&self, args: &[&str]) -> Result<Vec<u8>> {
        let mut cmd = self.tool.command().map_err(|e| e.to_string())?;
        let mut output = tempfile::tempfile().map_err(|e| e.to_string())?;
        let mut error = tempfile::tempfile().map_err(|e| e.to_string())?;
        let mut child = cmd
            .current_dir(&self.root)
            .args([
                "--no-pager",
                "-c",
                "color.ui=false",
                "-c",
                "core.quotePath=false",
            ])
            .args(args)
            .stdin(Stdio::null())
            .stdout(output.try_clone().map_err(|e| e.to_string())?)
            .stderr(error.try_clone().map_err(|e| e.to_string())?)
            .spawn()
            .map_err(|e| e.to_string())?;
        use std::{
            io::Seek,
            time::{Duration, Instant},
        };
        let start = Instant::now();
        let status = loop {
            if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
                break status;
            }
            if start.elapsed() > Duration::from_secs(180) {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Git timed out. Refresh to verify repository state.".into());
            }
            std::thread::sleep(Duration::from_millis(15));
        };
        if !status.success() && !(args.contains(&"--no-index") && status.code() == Some(1)) {
            error.rewind().map_err(|e| e.to_string())?;
            let mut buf = Vec::new();
            let _ = error.take(2048).read_to_end(&mut buf);
            let message = String::from_utf8_lossy(&buf);
            return Err(if message.trim().is_empty() || message.contains("://") {
                "Git command failed. Check your repository, credentials and upstream.".into()
            } else {
                message.trim().to_owned()
            });
        }
        output.rewind().map_err(|e| e.to_string())?;
        let mut data = Vec::new();
        output
            .take(MAX + 1)
            .read_to_end(&mut data)
            .map_err(|e| e.to_string())?;
        if data.len() as u64 > MAX {
            return Err("Git output exceeds 4 MiB. Narrow the selection in Terminal.".into());
        }
        Ok(data)
    }
    fn text(&self, args: &[&str]) -> Result<String> {
        Ok(String::from_utf8_lossy(&self.run(args)?).into_owned())
    }

    pub fn state(&self) -> Result<State> {
        let data = self.run(&[
            "status",
            "--porcelain=v1",
            "-z",
            "--branch",
            "--no-renames",
            "--untracked-files=all",
            "--ignored=matching",
        ])?;
        let mut records = data.split(|b| *b == 0);
        let branch = String::from_utf8_lossy(records.next().unwrap_or_default())
            .trim_start_matches("## ")
            .to_owned();
        let mut changes = Vec::new();
        for record in records.filter(|s| !s.is_empty()) {
            if record.len() < 4 || record[2] != b' ' {
                return Err("Invalid Git status".into());
            }
            let path = std::str::from_utf8(&record[3..])
                .map_err(|_| "Non-UTF-8 Git path. Use the terminal.")?
                .to_owned();
            if !Path::new(&path)
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_)))
            {
                return Err("Unexpected Git path".into());
            }
            changes.push(Change {
                index: record[0] as char,
                work: record[1] as char,
                path,
            });
        }
        let branches = self
            .text(&["branch", "--list", "--format=%(refname:short)"])?
            .lines()
            .map(str::to_owned)
            .collect();
        let stashes = self
            .text(&["stash", "list", "--format=%H %gs"])?
            .lines()
            .map(str::to_owned)
            .collect();
        let tracked = self.run(&["rev-parse", "--verify", "HEAD"]).is_ok();
        let history = if tracked {
            self.text(&[
                "log",
                "--graph",
                "--decorate=short",
                "--oneline",
                "-100",
                "--all",
            ])?
            .lines()
            .map(str::to_owned)
            .collect()
        } else {
            vec![]
        };
        let name = self
            .text(&["config", "--get", "user.name"])
            .unwrap_or_default();
        let email = self
            .text(&["config", "--get", "user.email"])
            .unwrap_or_default();
        let identity = if name.is_empty() || email.is_empty() {
            String::new()
        } else {
            format!("{} <{}>", name.trim(), email.trim())
        };
        Ok(State {
            identity,
            branch,
            changes,
            branches,
            stashes,
            history,
            tracked,
        })
    }

    pub fn diff(&self, change: &Change, staged: bool) -> Result<Vec<(String, String)>> {
        let mut args = vec![
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "--no-renames",
        ];
        if staged {
            args.push("--cached");
        }
        if change.index == '?' {
            let file = self.root.join(&change.path);
            if !file
                .symlink_metadata()
                .is_ok_and(|m| m.is_file() && m.len() <= MAX)
            {
                return Err("Preview requires a regular file under 4 MiB.".into());
            }
            args.extend(["--no-index", "--", "/dev/null"]);
        } else {
            args.push("--");
        }
        args.push(&change.path);
        Ok(split_diff(&self.text(&args)?))
    }

    pub fn apply(&self, action: &Action) -> Result<()> {
        use Action::*;
        match action {
            Stage(p) => self.run(&["add", "--", p])?,
            Unstage(p, true) => self.run(&["restore", "--staged", "--", p])?,
            Unstage(p, false) => self.run(&["rm", "--cached", "--", p])?,
            Switch(b) => self.run(&["switch", "--", b])?,
            Create(b) => {
                self.run(&["check-ref-format", "--branch", b])?;
                self.run(&["switch", "-c", b])?
            }
            Identity(text) => {
                let (name, email) = text
                    .strip_suffix('>')
                    .and_then(|s| s.rsplit_once('<'))
                    .ok_or("Enter Name <email>")?;
                if name.trim().is_empty()
                    || name.contains(['<', '>', '\n', '\r'])
                    || email.contains(['<', '>'])
                    || email.chars().any(char::is_whitespace)
                    || !email.contains('@')
                {
                    return Err("Enter Name <email>".into());
                }
                self.run(&["config", "--local", "user.name", name.trim()])?;
                self.run(&["config", "--local", "user.email", email])?
            }
            Commit(m) => self.run(&["commit", "-m", m])?,
            Pull => self.run(&["pull", "--ff-only", "--no-rebase"])?,
            Push => self.run(&["push", "--no-force"])?,
            Stash => self.run(&["stash", "push", "--include-untracked"])?,
            Apply(id) => self.run(&["stash", "apply", id])?,
            Drop(i, id) => {
                let reference = format!("stash@{{{i}}}");
                if self.text(&["rev-parse", "--verify", &reference])?.trim() != id {
                    return Err("Stash changed. Refresh first.".into());
                }
                self.run(&["stash", "drop", &reference])?
            }
            Ignore(p) => {
                let path = self.root.join(".gitignore");
                if path.symlink_metadata().is_ok_and(|m| !m.is_file()) {
                    return Err("Expected a regular .gitignore".into());
                }
                let mut pattern = String::from("\n/");
                if p.contains(['\r', '\n']) {
                    return Err("Multiline names cannot be ignored here.".into());
                }
                for c in p.chars() {
                    if matches!(c, '*' | '?' | '[' | ']' | '\\' | ' ') {
                        pattern.push('\\');
                    }
                    pattern.push(c);
                }
                pattern.push('\n');
                std::fs::OpenOptions::new()
                    .append(true)
                    .create(true)
                    .open(path)
                    .and_then(|mut f| f.write_all(pattern.as_bytes()))
                    .map_err(|e| e.to_string())?;
                vec![]
            }
        };
        Ok(())
    }
}

#[derive(Clone)]
pub enum Action {
    Stage(String),
    Unstage(String, bool),
    Switch(String),
    Create(String),
    Commit(String),
    Identity(String),
    Pull,
    Push,
    Stash,
    Apply(String),
    Drop(usize, String),
    Ignore(String),
}

fn split_diff(text: &str) -> Vec<(String, String)> {
    let mut rows = vec![];
    let mut left = vec![];
    let mut right = vec![];
    let flush = |out: &mut Vec<(String, String)>, a: &mut Vec<String>, b: &mut Vec<String>| {
        let n = a.len().max(b.len());
        a.resize(n, String::new());
        b.resize(n, String::new());
        out.extend(a.drain(..).zip(b.drain(..)));
    };
    let mut hunk = false;
    for line in text.lines().take(10000) {
        if line.starts_with("@@") {
            hunk = true;
        }
        if hunk && line.starts_with('-') {
            left.push(line.into());
            continue;
        }
        if hunk && line.starts_with('+') {
            right.push(line.into());
            continue;
        }
        flush(&mut rows, &mut left, &mut right);
        if hunk || line.starts_with("Binary") {
            rows.push((line.into(), line.into()));
        }
    }
    flush(&mut rows, &mut left, &mut right);
    if text.lines().count() > 10000 {
        rows.push(("Preview truncated".into(), String::new()));
    }
    rows
}

#[cfg(any(test, bundled_git))]
pub fn check() -> Result<()> {
    let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
    let repo = Repo {
        root: temp.path().into(),
        tool: Tool::default(),
    };
    let version = repo.text(&["--version"])?;
    if cfg!(bundled_git) && !version.starts_with("git version 2.56.1") {
        return Err(version);
    }
    repo.run(&["init", "-b", "main"])?;
    repo.apply(&Action::Identity(
        "FilePika Test <test@example.invalid>".into(),
    ))?;
    repo.run(&["config", "commit.gpgsign", "false"])?;
    let path = "test [1].txt";
    let file = repo.root.join(path);
    std::fs::write(&file, "first\n").map_err(|e| e.to_string())?;
    repo.apply(&Action::Stage(path.into()))?;
    repo.apply(&Action::Unstage(path.into(), false))?;
    repo.apply(&Action::Stage(path.into()))?;
    repo.apply(&Action::Commit("initial".into()))?;
    repo.apply(&Action::Create("topic".into()))?;
    repo.apply(&Action::Switch("main".into()))?;
    std::fs::write(&file, "second\n").map_err(|e| e.to_string())?;
    let state = repo.state()?;
    let change = state
        .changes
        .iter()
        .find(|c| c.path == path)
        .ok_or("Missing change")?;
    if !repo
        .diff(change, false)?
        .iter()
        .any(|(a, b)| a == "-first" && b == "+second")
    {
        return Err("Diff failed".into());
    }
    repo.apply(&Action::Stage(path.into()))?;
    repo.apply(&Action::Unstage(path.into(), true))?;
    repo.apply(&Action::Stash)?;
    let stashed = repo.state()?;
    let id = stashed
        .stashes
        .first()
        .and_then(|s| s.split_whitespace().next())
        .ok_or("Stash missing")?;
    repo.apply(&Action::Apply(id.into()))?;
    repo.apply(&Action::Drop(0, id.into()))?;
    std::fs::write(repo.root.join("build.tmp"), "test").map_err(|e| e.to_string())?;
    repo.apply(&Action::Ignore("build.tmp".into()))?;
    let result = repo.state()?;
    if result.branches.len() != 2
        || result.history.is_empty()
        || !result.stashes.is_empty()
        || !result
            .changes
            .iter()
            .any(|c| c.path == "build.tmp" && c.index == '!')
    {
        return Err("Repository self-test failed".into());
    }
    Ok(())
}

#[test]
fn repository_round_trip() {
    check().unwrap();
}

#[cfg(test)]
impl Repo {
    pub(crate) fn initialize_for_test(&self) {
        self.run(&["init", "-b", "main"]).unwrap();
    }
}

#[test]
fn push_and_pull_use_a_temporary_local_remote() {
    let dir = tempfile::tempdir().unwrap();
    let tool = Tool::default();
    let make = |name: &str| {
        let root = dir.path().join(name);
        std::fs::create_dir(&root).unwrap();
        Repo {
            root,
            tool: tool.clone(),
        }
    };
    let remote = make("remote");
    remote.run(&["init", "--bare", "-b", "main"]).unwrap();
    let a = make("first");
    let b = make("second");
    for repo in [&a, &b] {
        repo.initialize_for_test();
        repo.apply(&Action::Identity("Test <test@example.invalid>".into()))
            .unwrap();
        repo.run(&["config", "commit.gpgsign", "false"]).unwrap();
        repo.run(&["remote", "add", "origin", remote.root.to_str().unwrap()])
            .unwrap();
        repo.run(&["config", "branch.main.remote", "origin"])
            .unwrap();
        repo.run(&["config", "branch.main.merge", "refs/heads/main"])
            .unwrap();
    }
    for contents in ["first", "next"] {
        std::fs::write(a.root.join("note"), contents).unwrap();
        a.apply(&Action::Stage("note".into())).unwrap();
        a.apply(&Action::Commit(contents.into())).unwrap();
        a.apply(&Action::Push).unwrap();
        b.apply(&Action::Pull).unwrap();
        assert_eq!(
            std::fs::read_to_string(b.root.join("note")).unwrap(),
            contents
        );
    }
}
