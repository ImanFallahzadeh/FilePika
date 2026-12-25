use super::*;
use std::{collections::HashMap, path::Path};

#[derive(Default)]
pub(crate) struct Tree {
    nodes: HashMap<PathBuf, Node>,
}

enum Node {
    Loading {
        _task: Task<()>,
    },
    Ready {
        folders: Vec<(PathBuf, bool)>,
        limit: usize,
    },
    Failed(String),
}

impl Browser {
    fn expand_folder(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let dir = path.clone();
        let scan = cx.background_spawn(async move {
            Listing::read(&dir).map(|listing| {
                listing
                    .entries
                    .into_iter()
                    .filter(|entry| entry.folder)
                    .map(|entry| (entry.path, entry.hidden))
                    .collect::<Vec<_>>()
            })
        });
        let key = path.clone();
        let task = cx.spawn(async move |this, cx| {
            let result = scan.await;
            let _ = this.update(cx, |browser, cx| {
                let node = match result {
                    Ok(folders) => Node::Ready { folders, limit: 50 },
                    Err(e) => Node::Failed(e.to_string()),
                };
                browser.tree.nodes.insert(key, node);
                cx.notify();
            });
        });
        self.tree.nodes.insert(path, Node::Loading { _task: task });
        cx.notify();
    }

    pub(crate) fn refresh_tree(&mut self, cx: &mut Context<Self>) {
        for path in self.tree.nodes.keys().cloned().collect::<Vec<_>>() {
            self.expand_folder(path, cx);
        }
    }

    pub(super) fn tree_toggle(
        &self,
        path: &Path,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let expanded = self.tree.nodes.contains_key(path);
        let path = path.to_owned();
        let id = format!("expand-{}", path.display());
        div()
            .id(SharedString::from(id.clone()))
            .debug_selector(move || id.clone())
            .size(px(20.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded_md()
            .cursor_pointer()
            .hover(move |el| el.bg(rgb(t.hover)))
            .child(
                icon(
                    if expanded {
                        "M5 9L12 16L19 9"
                    } else {
                        "M9 5L16 12L9 19"
                    },
                    t.muted,
                )
                .size(px(14.)),
            )
            .on_click(cx.listener(move |s, _, _, cx| {
                if s.tree.nodes.contains_key(&path) {
                    s.tree.nodes.retain(|key, _| !key.starts_with(&path));
                    cx.notify();
                } else {
                    s.expand_folder(path.clone(), cx);
                }
            }))
    }

    pub(super) fn tree_children(
        &self,
        parent: &Path,
        depth: usize,
        t: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let indent = px(6. + depth.min(6) as f32 * 9.);
        let mut group = div().text_xs();
        let note = |msg: String| {
            div()
                .pl(indent + px(20.))
                .py_1()
                .text_color(rgb(t.muted))
                .child(msg)
        };
        let (folders, limit) = match self.tree.nodes.get(parent) {
            None => return group,
            Some(Node::Loading { .. }) => return group.child(note("Loading…".into())),
            Some(Node::Failed(error)) => return group.child(note(error.clone())),
            Some(Node::Ready { folders, limit }) => (folders, *limit),
        };
        let mut shown = 0;
        for (path, hidden) in folders {
            if *hidden && !self.current().hidden {
                continue;
            }
            if shown == limit {
                let key = parent.to_owned();
                return group.child(
                    div()
                        .id(SharedString::from(format!("more-{}", parent.display())))
                        .pl(indent)
                        .py_1()
                        .text_color(rgb(t.accent))
                        .cursor_pointer()
                        .child("Show more")
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if let Some(Node::Ready { limit, .. }) = s.tree.nodes.get_mut(&key) {
                                *limit += 50;
                                cx.notify();
                            }
                        })),
                );
            }
            shown += 1;
            let dest = path.clone();
            let id = format!("tree-{}", path.display());
            let active = self.current().history.current() == path;
            let label = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            group = group.child(
                row()
                    .pl(indent)
                    .gap_1()
                    .child(self.tree_toggle(path, t, cx))
                    .child(
                        row()
                            .id(SharedString::from(id.clone()))
                            .debug_selector(move || id.clone())
                            .flex_1()
                            .min_w_0()
                            .h(px(27.))
                            .gap_1()
                            .rounded_md()
                            .cursor_pointer()
                            .when(active, |el| el.bg(rgb(t.active)))
                            .hover(move |el| el.bg(rgb(t.hover)))
                            .child(icon(FOLDER, t.accent).size(px(14.)))
                            .child(div().min_w_0().truncate().child(label))
                            .on_click(cx.listener(move |s, e: &ClickEvent, w, cx| {
                                w.focus(&s.focus, cx);
                                if e.modifiers().control || e.modifiers().platform {
                                    s.new_tab(dest.clone(), cx)
                                } else {
                                    s.visit(dest.clone(), cx)
                                }
                            })),
                    ),
            );
            if self.tree.nodes.contains_key(path) {
                group = group.child(self.tree_children(path, depth + 1, t, cx));
            }
        }
        if shown == 0 {
            group = group.child(note("No subfolders".into()));
        }
        group
    }
}
