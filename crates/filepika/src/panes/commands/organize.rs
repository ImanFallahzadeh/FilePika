use super::*;
use crate::library::Tag;

const COLORS: [u32; 7] = [
    0x4599f5, 0x27bd94, 0xf2bd40, 0xf68944, 0xf15c76, 0xb783fa, 0x8796a9,
];

enum Target {
    Selection(Vec<PathBuf>),
    Smart(String),
}
pub(super) struct Dialog {
    target: Target,
    name: Prompt,
    color: u32,
    error: String,
}

impl Dialog {
    fn apply(&self, lib: &mut Library) -> Result<(), String> {
        let name = self.name.text.trim();
        if name.is_empty() || name.chars().count() > 48 || name.chars().any(char::is_control) {
            return Err("Use a name of 1–48 characters".into());
        }
        let key = name.to_lowercase();
        match &self.target {
            Target::Smart(query) => {
                if lib.smart.iter().any(|(n, _)| n.to_lowercase() == key) {
                    return Err("A smart folder already has this name".into());
                }
                lib.smart.insert(0, (name.into(), query.clone()));
            }
            Target::Selection(paths) => {
                if name.contains(char::is_whitespace) {
                    return Err("Use a single word or hyphens, like work-in-progress".into());
                }
                if let Some(tag) = lib.tags.iter_mut().find(|t| t.name.to_lowercase() == key) {
                    tag.color = self.color;
                    tag.paths.extend(paths.iter().cloned());
                } else {
                    lib.tags.push(Tag {
                        name: name.into(),
                        color: self.color,
                        paths: paths.iter().cloned().collect(),
                    });
                }
            }
        }
        lib.save();
        Ok(())
    }

    pub(super) fn card(&self, t: Palette, cx: &mut Context<Workspace>) -> Div {
        let mut card = div()
            .flex()
            .flex_col()
            .gap_3()
            .w(px(460.))
            .p_5()
            .rounded_xl()
            .shadow_lg()
            .bg(rgb(t.canvas))
            .text_sm();
        let title = match &self.target {
            Target::Smart(_) => "Save smart folder".into(),
            Target::Selection(paths) => format!("Tags & colors · {} selected", paths.len()),
        };
        card = card.child(div().text_lg().font_weight(FontWeight::BOLD).child(title));
        match &self.target {
            Target::Smart(query) => {
                card = card.child(
                    div()
                        .truncate()
                        .text_color(rgb(t.muted))
                        .child(query.clone()),
                )
            }
            Target::Selection(paths) => {
                let mut tags = div().id("tag-list").max_h(px(142.)).overflow_y_scroll();
                for (i, tag) in cx.global::<Library>().tags.iter().enumerate() {
                    let count = paths.iter().filter(|p| tag.paths.contains(*p)).count();
                    let label = if count == paths.len() {
                        "Remove"
                    } else {
                        "Add"
                    };
                    let name = tag.name.clone();
                    let color = tag.color;
                    let key = name.clone();
                    tags = tags.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().size(px(12.)).rounded_full().bg(rgb(color)))
                            .child(
                                div()
                                    .id(("edit-tag", i))
                                    .flex_1()
                                    .truncate()
                                    .cursor_pointer()
                                    .hover(move |s| s.text_color(rgb(t.accent)))
                                    .child(name.clone())
                                    .on_click(cx.listener(move |s, _, _, cx| {
                                        let d = s.ops.organize.as_mut().unwrap();
                                        d.name = field(name.clone());
                                        d.color = color;
                                        cx.notify()
                                    })),
                            )
                            .child(
                                div()
                                    .id(("toggle-tag", i))
                                    .cursor_pointer()
                                    .rounded_md()
                                    .px_2()
                                    .py_1()
                                    .hover(move |s| s.bg(rgb(t.hover)))
                                    .child(format!("{label}  {count}/{}", paths.len()))
                                    .on_click(
                                        cx.listener(move |s, _, _, cx| s.toggle_tag(&key, cx)),
                                    ),
                            ),
                    );
                }
                card = card.child(tags).child(
                    div()
                        .text_xs()
                        .text_color(rgb(t.muted))
                        .child("Enter a new tag or click a name to edit its color for all items."),
                );
            }
        }
        card = card.child(self.name.input(t));
        if matches!(self.target, Target::Selection(_)) {
            card = card.child(
                div()
                    .flex()
                    .gap_2()
                    .children(COLORS.into_iter().enumerate().map(|(i, color)| {
                        div()
                            .id(("tag-color", i))
                            .debug_selector(move || format!("tag-color-{i}"))
                            .size(px(26.))
                            .rounded_full()
                            .cursor_pointer()
                            .bg(rgb(color))
                            .when(self.color == color, |s| {
                                s.border_2().border_color(rgb(t.text))
                            })
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.ops.organize.as_mut().unwrap().color = color;
                                cx.notify()
                            }))
                    })),
            );
        }
        card = card
            .when(!self.error.is_empty(), |s| {
                s.child(div().text_color(rgb(t.error)).child(self.error.clone()))
            })
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        button("organization-close", "Close", t).on_click(cx.listener(
                            |s, _, _, cx| {
                                s.ops.organize = None;
                                cx.notify()
                            },
                        )),
                    )
                    .child(
                        button(
                            "organization-save",
                            if matches!(self.target, Target::Smart(_)) {
                                "Save"
                            } else {
                                "Apply tag"
                            },
                            t,
                        )
                        .bg(rgb(t.active))
                        .on_click(cx.listener(|s, _, _, cx| s.apply_organization(cx))),
                    ),
            );
        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x00000088))
            .flex()
            .items_center()
            .justify_center()
            .child(card)
    }
}

impl Workspace {
    pub(super) fn edit_tags(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.ops.organize = Some(Dialog {
            target: Target::Selection(paths),
            name: field(String::new()),
            color: COLORS[0],
            error: String::new(),
        });
        cx.notify();
    }
    pub(super) fn suggest_tag(&mut self, paths: Vec<PathBuf>, name: &str, cx: &mut Context<Self>) {
        self.edit_tags(paths, cx);
        if let Some(dialog) = &mut self.ops.organize {
            dialog.name = field(name.to_owned());
            if let Some(tag) = cx
                .global::<Library>()
                .tags
                .iter()
                .find(|t| t.name.eq_ignore_ascii_case(name))
            {
                dialog.color = tag.color
            }
        }
    }
    pub(super) fn save_smart(&mut self, query: String, cx: &mut Context<Self>) {
        self.ops.organize = Some(Dialog {
            target: Target::Smart(query.clone()),
            name: field(query.chars().take(48).collect()),
            color: 0,
            error: String::new(),
        });
        cx.notify();
    }
    fn toggle_tag(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(Dialog {
            target: Target::Selection(paths),
            ..
        }) = &self.ops.organize
        else {
            return;
        };
        let lib = cx.global_mut::<Library>();
        if let Some(tag) = lib.tags.iter_mut().find(|t| t.name == key) {
            if paths.iter().all(|p| tag.paths.contains(p)) {
                for p in paths {
                    tag.paths.remove(p);
                }
                lib.tags.retain(|t| !t.paths.is_empty());
            } else {
                tag.paths.extend(paths.iter().cloned());
            }
            lib.save();
        }
        cx.notify();
    }
    fn apply_organization(&mut self, cx: &mut Context<Self>) {
        if let Some(d) = &mut self.ops.organize {
            match d.apply(cx.global_mut::<Library>()) {
                Ok(()) => self.ops.organize = None,
                Err(error) => d.error = error,
            }
        }
        cx.notify();
    }
    pub(super) fn organize_key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) {
        cx.stop_propagation();
        match e.keystroke.key.as_str() {
            "escape" => self.ops.organize = None,
            "enter" => {
                if !e.is_held {
                    self.apply_organization(cx)
                }
            }
            _ => {
                let d = self.ops.organize.as_mut().unwrap();
                d.name.edit(&e.keystroke, cx);
                if matches!(d.target, Target::Selection(_)) {
                    let key = d.name.text.trim().to_lowercase();
                    if let Some(tag) = cx
                        .global::<Library>()
                        .tags
                        .iter()
                        .find(|t| t.name.to_lowercase() == key)
                    {
                        d.color = tag.color;
                    }
                }
                d.error.clear();
            }
        }
        cx.notify();
    }
}
