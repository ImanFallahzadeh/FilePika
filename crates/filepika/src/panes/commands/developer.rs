use super::*;
use crate::git::{Action, Repo, State};

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Changes,
    Branches,
    Stashes,
    History,
    Identity,
    Diff,
}

pub(super) struct Panel {
    repo: Repo,
    state: Option<State>,
    input: Prompt,
    page: Page,
    busy: bool,
    message: String,
    confirm: Option<Action>,
    diff: Vec<(String, String)>,
    diff_path: String,
}

enum Request {
    Refresh,
    Run(Action),
    Diff(crate::git::Change, bool),
}
enum Response {
    Loaded(State),
    Diff(String, Vec<(String, String)>),
}

impl Workspace {
    pub(super) fn open_developer(&mut self, cx: &mut Context<Self>) {
        if self.ops.running.is_some() || self.ops.developer.is_some() {
            return;
        }
        let Some(path) = self.terminal_folder(false, cx) else {
            return;
        };
        self.ops.menu = None;
        let tool = self.ops.git_tool.clone();
        let Some(repo) = Repo::find(&path, tool) else {
            self.ops.failed = true;
            self.ops.status =
                "No Git repository here. Use git init or git clone in Terminal (Ctrl+J).".into();
            cx.notify();
            return;
        };
        self.ops.developer = Some(Panel {
            repo,
            state: None,
            input: field(String::new()),
            page: Page::Changes,
            busy: false,
            message: "Load only a trusted repository. Git may run configured hooks and filters."
                .into(),
            confirm: None,
            diff: vec![],
            diff_path: String::new(),
        });
        cx.notify();
    }

    fn git_request(&mut self, request: Request, cx: &mut Context<Self>) {
        let Some(panel) = self.ops.developer.as_mut() else {
            return;
        };
        if panel.busy {
            return;
        }
        panel.busy = true;
        panel.confirm = None;
        panel.message = "Running Git…".into();
        let repo = panel.repo.clone();
        let changed = matches!(request, Request::Run(_));
        let clear = matches!(request, Request::Run(Action::Commit(_) | Action::Create(_)));
        let task = cx.background_spawn(async move {
            match request {
                Request::Diff(change, staged) => repo
                    .diff(&change, staged)
                    .map(|rows| Response::Diff(change.path, rows)),
                Request::Refresh => repo.state().map(Response::Loaded),
                Request::Run(action) => repo
                    .apply(&action)
                    .and_then(|_| repo.state())
                    .map(Response::Loaded),
            }
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |s, cx| {
                let Some(panel) = s.ops.developer.as_mut() else {
                    return;
                };
                panel.busy = false;
                match result {
                    Ok(Response::Loaded(state)) => {
                        let badges = state.badges(&panel.repo.root);
                        for pane in &s.panes {
                            pane.update(cx, |b, cx| {
                                b.git_badges = badges.clone();
                                if changed {
                                    for i in 0..b.tabs.len() {
                                        if b.tabs[i].history.current().starts_with(&panel.repo.root)
                                        {
                                            b.load_at(i, cx);
                                        }
                                    }
                                }
                                cx.notify();
                            });
                        }
                        let staged = state.changes.iter().filter(|c| c.staged()).count();
                        panel.message = format!(
                            "{staged} staged  ·  {} local branches  ·  {} stashes",
                            state.branches.len(),
                            state.stashes.len()
                        );
                        panel.state = Some(state);
                        if clear {
                            panel.input = field(String::new());
                        }
                        if panel.page == Page::Diff {
                            panel.page = Page::Changes;
                        }
                    }
                    Ok(Response::Diff(path, rows)) => {
                        panel.page = Page::Diff;
                        panel.diff_path = path;
                        panel.diff = rows;
                        panel.message = "Before / After · Changes returns to the file list.".into();
                    }
                    Err(err) => {
                        panel.message = err;
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn confirm_git(&mut self, action: Action, message: String, cx: &mut Context<Self>) {
        if let Some(p) = &mut self.ops.developer
            && !p.busy
        {
            p.confirm = Some(action);
            p.message = message;
            cx.notify();
        }
    }

    fn submit_git(&mut self, cx: &mut Context<Self>) {
        let Some(p) = &mut self.ops.developer else {
            return;
        };
        if p.busy {
            return;
        }
        if let Some(action) = p.confirm.take() {
            self.git_request(Request::Run(action), cx);
            return;
        }
        if p.state.is_none() {
            self.git_request(Request::Refresh, cx);
            return;
        }
        let text = p.input.text.trim().to_owned();
        if text.is_empty() {
            p.message = "Enter a commit message or branch name.".into();
            cx.notify();
            return;
        }
        match p.page {
            Page::Identity => self.confirm_git(
                Action::Identity(text),
                "Save commit identity for this repository only?".into(),
                cx,
            ),
            Page::Changes => self.confirm_git(
                Action::Commit(text),
                "Commit all staged changes?".into(),
                cx,
            ),
            Page::Branches => self.confirm_git(
                Action::Create(text),
                "Create and switch to this branch?".into(),
                cx,
            ),
            _ => {}
        }
    }

    pub(super) fn developer_key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let Some(p) = &mut self.ops.developer else {
            return;
        };
        if p.busy {
            return;
        }
        match e.keystroke.key.as_str() {
            "escape" if p.confirm.is_some() => {
                p.confirm = None;
                p.message.clear();
            }
            "escape" if p.page == Page::Diff => p.page = Page::Changes,
            "escape" => self.ops.developer = None,
            "enter" if !e.is_held => self.submit_git(cx),
            "f5" if p.state.is_some() => self.git_request(Request::Refresh, cx),
            _ if p.confirm.is_none()
                && p.state.is_some()
                && matches!(p.page, Page::Changes | Page::Branches | Page::Identity) =>
            {
                p.input.edit(&e.keystroke, cx)
            }
            _ => {}
        }
        cx.notify();
    }

    pub(super) fn open_editor(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(folder) = self.terminal_folder(false, cx) else {
            return;
        };
        let tab = self.panes[self.active].read(cx).current();
        let paths = tab.selected_paths();
        let target = if paths.len() == 1 {
            paths[0].clone()
        } else {
            folder
        };
        match editor(index, target) {
            Ok(()) => {
                self.ops.status = "Editor launched".into();
                self.ops.failed = false;
            }
            Err(e) => {
                self.ops.status = e;
                self.ops.failed = true;
            }
        }
        cx.notify();
    }
}

fn editor(index: usize, target: PathBuf) -> Result<(), String> {
    use std::process::Command as Process;
    let label = ["Visual Studio Code", "Cursor", "Zed"][index];
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = Process::new("/usr/bin/open");
        c.args(["-a", label]);
        c
    };
    #[cfg(not(target_os = "macos"))]
    let mut cmd = {
        #[cfg(windows)]
        let mut candidates = {
            let rel = [
                r"Microsoft VS Code\Code.exe",
                r"cursor\Cursor.exe",
                r"Zed\Zed.exe",
            ][index];
            let mut v = Vec::new();
            if let Some(d) = dirs::data_local_dir() {
                v.push(d.join("Programs").join(rel));
                v.push(d.join(rel));
            }
            if let Some(d) = std::env::var_os("ProgramFiles") {
                v.push(PathBuf::from(d).join(rel));
            }
            v
        };
        #[cfg(not(windows))]
        let mut candidates = Vec::new();
        let exe = format!(
            "{}{}",
            ["code", "cursor", "zed"][index],
            std::env::consts::EXE_SUFFIX
        );
        candidates.extend(
            std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
                .map(|d| d.join(&exe)),
        );
        let path = candidates
            .into_iter()
            .find(|p| p.is_absolute() && p.is_file())
            .ok_or_else(|| format!("Install {label} or add its executable to PATH."))?;
        Process::new(path)
    };
    let mut child = cmd
        .arg(target)
        .spawn()
        .map_err(|e| format!("{label}: {e}"))?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

fn line() -> Div {
    div().flex().items_center().gap_1().min_w_0()
}
fn link(id: &'static str, index: usize, label: &'static str, color: u32) -> Stateful<Div> {
    div()
        .id((id, index))
        .cursor_pointer()
        .px_2()
        .text_xs()
        .text_color(rgb(color))
        .child(label)
}
impl Panel {
    fn row(&self, index: usize, t: Palette, cx: &mut Context<Workspace>) -> Option<Div> {
        let state = self.state.as_ref()?;
        let mut row = line()
            .h(px(32.))
            .px_1()
            .hover(move |el| el.bg(rgb(t.hover)));
        match self.page {
            Page::Identity => return None,
            Page::Changes => {
                let c = state.changes.get(index)?.clone();
                let path = c.path.clone();
                row = row
                    .child(
                        div()
                            .w(px(72.))
                            .text_xs()
                            .text_color(rgb(if c.staged() { t.mint } else { t.accent }))
                            .child(c.label()),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(path.clone()));
                if c.index == '!' {
                    return Some(row);
                }
                if c.staged() {
                    let change = c.clone();
                    let name = path.clone();
                    let tracked = state.tracked;
                    row =
                        row.child(link("cached", index, "Staged diff", t.blue).on_click(
                            cx.listener(move |s, _, _, cx| {
                                s.git_request(Request::Diff(change.clone(), true), cx)
                            }),
                        ))
                        .child(
                            link("unstage", index, "Unstage", t.accent).on_click(cx.listener(
                                move |s, _, _, cx| {
                                    s.git_request(
                                        Request::Run(Action::Unstage(name.clone(), tracked)),
                                        cx,
                                    )
                                },
                            )),
                        );
                }
                if c.work != ' ' {
                    let name = path.clone();
                    let new = c.index == '?';
                    row = row
                        .child(link("diff", index, "Diff", t.blue).on_click(cx.listener(
                            move |s, _, _, cx| s.git_request(Request::Diff(c.clone(), false), cx),
                        )))
                        .child(link("stage", index, "Stage", t.mint).on_click(cx.listener(
                            move |s, _, _, cx| {
                                s.git_request(Request::Run(Action::Stage(name.clone())), cx)
                            },
                        )));
                    if new {
                        row = row.child(link("ignore", index, "Ignore", t.muted).on_click(
                            cx.listener(move |s, _, _, cx| {
                                s.confirm_git(
                                    Action::Ignore(path.clone()),
                                    format!("Add /{path} to .gitignore?"),
                                    cx,
                                )
                            }),
                        ));
                    }
                }
            }
            Page::Branches => {
                let name = state.branches.get(index)?.clone();
                row = row
                    .child(div().flex_1().truncate().child(name.clone()))
                    .child(
                        link("switch", index, "Switch", t.accent).on_click(cx.listener(
                            move |s, _, _, cx| {
                                s.confirm_git(
                                    Action::Switch(name.clone()),
                                    format!("Switch to {name}?"),
                                    cx,
                                )
                            },
                        )),
                    );
            }
            Page::Stashes => {
                let (id, msg) = state.stashes.get(index)?.split_once(' ')?;
                let apply = id.to_owned();
                let drop_id = apply.clone();
                row = row
                    .child(div().flex_1().truncate().child(format!("{index} · {msg}")))
                    .child(link("apply", index, "Apply", t.mint).on_click(cx.listener(
                        move |s, _, _, cx| {
                            s.confirm_git(
                                Action::Apply(apply.clone()),
                                format!("Apply stash {index} and keep the saved copy?"),
                                cx,
                            )
                        },
                    )))
                    .child(link("drop", index, "Drop", t.error).on_click(cx.listener(
                        move |s, _, _, cx| {
                            s.confirm_git(
                                Action::Drop(index, drop_id.clone()),
                                format!("Permanently drop stash {index}?"),
                                cx,
                            )
                        },
                    )));
            }
            Page::History => {
                row = row
                    .font_family("monospace")
                    .text_xs()
                    .child(div().truncate().child(state.history.get(index)?.clone()))
            }
            Page::Diff => {
                let (left, right) = self.diff.get(index)?;
                for (text, mark, color) in [(left, '-', t.error), (right, '+', t.mint)] {
                    row = row.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .font_family("monospace")
                            .text_xs()
                            .text_color(rgb(if text.starts_with(mark) {
                                color
                            } else {
                                t.text
                            }))
                            .truncate()
                            .child(text.clone()),
                    );
                }
            }
        }
        Some(row)
    }

    pub(super) fn card(&self, t: Palette, cx: &mut Context<Workspace>) -> Div {
        let mut header = line()
            .child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(t.accent))
                    .child("Git"),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(self.repo.root.display().to_string()),
            );
        if !self.busy {
            header = header.child(button("git-close", "Close", t).on_click(cx.listener(
                |s, _, _, cx| {
                    s.ops.developer = None;
                    cx.notify();
                },
            )));
        }
        let mut card = div()
            .w(px(900.))
            .max_w(relative(0.96))
            .rounded_xl()
            .p_3()
            .shadow_lg()
            .bg(rgb(t.canvas))
            .flex()
            .flex_col()
            .gap_2()
            .child(header);
        if let Some(state) = &self.state {
            let mut nav = line();
            for (page, label) in [
                (Page::Changes, "Changes"),
                (Page::Branches, "Branches"),
                (Page::Stashes, "Stashes"),
                (Page::History, "History"),
                (Page::Identity, "Identity"),
            ] {
                nav = nav.child(
                    button(label, label, t)
                        .px_2()
                        .when(self.page == page, |b| {
                            b.bg(rgb(t.active)).text_color(rgb(t.accent))
                        })
                        .when(!self.busy, |b| {
                            b.on_click(cx.listener(move |s, _, _, cx| {
                                if let Some(p) = &mut s.ops.developer {
                                    if page == Page::Identity {
                                        p.input = field(p.state.as_ref().unwrap().identity.clone());
                                    } else if p.page == Page::Identity
                                        || (p.page == Page::Branches) != (page == Page::Branches)
                                    {
                                        p.input = field(String::new());
                                    }
                                    p.page = page;
                                    p.confirm = None;
                                    p.message.clear();
                                    cx.notify();
                                }
                            }))
                        }),
                );
            }
            nav = nav.child(div().flex_1()).child(
                button("git-refresh", "Refresh", t)
                    .on_click(cx.listener(|s, _, _, cx| s.git_request(Request::Refresh, cx))),
            );
            card = card.child(nav);
            let mut branch = line().child(div().flex_1().truncate().text_color(rgb(t.blue)).child(
                if self.page == Page::Diff {
                    self.diff_path.clone()
                } else {
                    state.branch.clone()
                },
            ));
            if self.page != Page::Diff {
                for (label, action, question) in [
                    (
                        "Pull",
                        Action::Pull,
                        "Pull the upstream branch (fast-forward only)?",
                    ),
                    ("Push", Action::Push, "Push to the configured remote?"),
                    (
                        "Stash",
                        Action::Stash,
                        "Save tracked and untracked changes and clean the working tree?",
                    ),
                ] {
                    branch = branch.child(button(label, label, t).when(!self.busy, |b| {
                        b.on_click(cx.listener(move |s, _, _, cx| {
                            s.confirm_git(action.clone(), question.into(), cx)
                        }))
                    }));
                }
            }
            card = card.child(branch);
            let count = match self.page {
                Page::Changes => state.changes.len(),
                Page::Branches => state.branches.len(),
                Page::Stashes => state.stashes.len(),
                Page::History => state.history.len(),
                Page::Identity => 0,
                Page::Diff => self.diff.len(),
            };
            let rows = cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                range
                    .filter_map(|i| s.ops.developer.as_ref()?.row(i, t, cx))
                    .collect::<Vec<_>>()
            });
            card = card.child(
                div()
                    .h(px(192.))
                    .rounded_md()
                    .bg(rgb(t.rail))
                    .when(count > 0, |el| {
                        el.child(
                            uniform_list(("git-rows", self.page as usize), count, rows).size_full(),
                        )
                    })
                    .when(count == 0, |el| {
                        el.child(div().p_3().text_color(rgb(t.muted)).child(match self.page {
                            Page::Changes => "Working tree clean",
                            Page::Branches => "No branches yet",
                            Page::Stashes => "No saved stashes",
                            Page::History => "No commits yet",
                            Page::Identity=>"Enter your commit identity as Name <email>. Saved in the local repository.",
                            Page::Diff => "No text changes",
                        }))
                    }),
            );
            if matches!(self.page, Page::Changes | Page::Branches | Page::Identity)
                && self.confirm.is_none()
            {
                let label = if self.page == Page::Changes {
                    "Commit staged"
                } else if self.page == Page::Identity {
                    "Save identity"
                } else {
                    "Create branch"
                };
                card = card.child(
                    line()
                        .child(div().flex_1().min_w_0().child(self.input.input(t)))
                        .child(
                            button("git-submit", label, t)
                                .bg(rgb(t.surface))
                                .on_click(cx.listener(|s, _, _, cx| s.submit_git(cx))),
                        ),
                );
            }
        }
        let mut footer = line().child(
            div()
                .text_xs()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(rgb(t.accent))
                .child(self.message.clone()),
        );
        if !self.busy && (self.state.is_none() || self.confirm.is_some()) {
            footer = footer.child(
                button(
                    "git-confirm",
                    if self.state.is_none() {
                        "Load repository"
                    } else {
                        "Confirm"
                    },
                    t,
                )
                .bg(rgb(t.active))
                .on_click(cx.listener(|s, _, _, cx| s.submit_git(cx))),
            );
        }
        if self.confirm.is_some() {
            footer = footer.child(button("git-cancel", "Cancel", t).on_click(cx.listener(
                |s, _, _, cx| {
                    if let Some(p) = &mut s.ops.developer {
                        p.confirm = None;
                        p.message.clear();
                        cx.notify();
                    }
                },
            )));
        }
        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x00000088))
            .flex()
            .items_center()
            .justify_center()
            .child(card.child(footer))
    }
}

#[cfg(test)]
mod tests {
    use super::Workspace;
    use gpui::TestAppContext;

    #[gpui::test]
    fn git_opens_only_on_demand_and_exposes_status(cx: &mut TestAppContext) {
        let folder = tempfile::tempdir().unwrap();
        let repo = crate::git::Repo {
            root: folder.path().into(),
            tool: Default::default(),
        };
        repo.initialize_for_test();
        let note = folder.path().join("note.txt");
        std::fs::write(&note, "hello").unwrap();
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(folder.path().into(), w, cx));
        cx.simulate_keystrokes("ctrl-shift-b");
        cx.run_until_parked();
        ws.read_with(cx, |s, _| {
            assert!(s.ops.developer.as_ref().unwrap().state.is_none())
        });
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        ws.read_with(cx, |s, cx| {
            let panel = s.ops.developer.as_ref().unwrap();
            assert!(panel.state.is_some(), "{}", panel.message);
            assert_eq!(s.panes[0].read(cx).git_badges.get(&note), Some(&"New"));
        });
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        ws.read_with(cx, |s, _| assert!(s.ops.developer.is_none()));
    }
}
