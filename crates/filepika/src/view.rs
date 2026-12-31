use super::*;
use theme::{Palette, Theme};
mod navigation;
pub(super) use navigation::Tree;
const SUN: &str = "M16 12A4 4 0 1 1 8 12A4 4 0 1 1 16 12M12 2V4M12 20V22M2 12H4M20 12H22M5 5L6.5 6.5M17.5 17.5L19 19M19 5L17.5 6.5M5 19L6.5 17.5";
const MOON: &str = "M21 14A9 9 0 0 1 10 3A9 9 0 1 0 21 14Z";
const BOOKMARK: &str = "M6 4Q6 3 7 3H17Q18 3 18 4V21L12 16L6 21Z";
const STAR: &str = "M12 3L15 9L22 10L17 15L18 22L12 18L6 22L7 15L2 10L9 9Z";
const CLOCK: &str = "M3 12A9 9 0 1 0 12 3A9 9 0 0 0 3 12M12 7V12L16 14";
const SEARCH: &str = "M17 10A7 7 0 1 1 3 10A7 7 0 1 1 17 10M15 15L21 21";
const EYE: &str = "M2 12Q12 -2 22 12Q12 26 2 12ZM15 12A3 3 0 1 1 9 12A3 3 0 1 1 15 12";
pub(super) fn icon(path: &str, color: u32) -> Svg {
    let data = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="{path}" fill="none" stroke="black" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/></svg>"#
    );
    svg()
        .data(data.as_bytes())
        .size(px(18.))
        .flex_shrink_0()
        .text_color(rgb(color))
}
fn mascot() -> std::sync::Arc<RenderImage> {
    use std::sync::{Arc, OnceLock};
    static ICON: OnceLock<Arc<RenderImage>> = OnceLock::new();
    ICON.get_or_init(|| {
        let mut pixels = app_icon();
        // GPUI renders BGRA pixels.
        for pixel in pixels.pixels_mut() {
            pixel.0.swap(0, 2);
        }
        Arc::new(RenderImage::new(vec![image::Frame::new(pixels)]))
    })
    .clone()
}
fn row() -> Div {
    div().flex().items_center().gap_2()
}
pub(super) fn control(t: Palette, id: &'static str) -> Stateful<Div> {
    row()
        .id(id)
        .debug_selector(|| id.to_string())
        .px_3()
        .h(px(34.))
        .rounded_md()
        .cursor_pointer()
        .hover(|s| s.bg(rgb(t.hover)))
}
pub(super) fn bytes(n: u64) -> String {
    if n < 1024 {
        return format!("{n} B");
    }
    let mut value = n as f64;
    for unit in ["KiB", "MiB", "GiB", "TiB", "PiB", "EiB"] {
        value /= 1024.;
        if value < 1024. {
            return format!("{value:.1} {unit}");
        }
    }
    unreachable!()
}
const FOLDER: &str = "M2 7V5Q2 3 4 3H10L13 6H20Q22 6 22 8V19Q22 21 20 21H4Q2 21 2 19ZM2 10H22";
const FILE: &str = "M5 2H14L20 8V22H5ZM14 2V8H20M9 13H16M9 17H14";
pub(super) const PLACE_ICONS: [&str; 8] = [
    "M3 10L12 3L21 10V21H15V14H9V21H3Z",
    "M2 4H22V17H2ZM12 17V21M7 21H17",
    FILE,
    "M12 3V16M6 10L12 16L18 10M3 16V21H21V16",
    "M3 3H21V21H3ZM3 17L9 11L13 15L16 12L21 17M15 8H16",
    "M9 17V5L20 3V15M9 17A3 3 0 1 1 3 17A3 3 0 1 1 9 17M20 15A3 3 0 1 1 14 15A3 3 0 1 1 20 15",
    "M2 6H15V18H2ZM15 10L22 6V18L15 14Z",
    "M2 14L5 4H19L22 14V20H2ZM2 14H22M6 17H7",
];

pub(super) const ICON_SCALES: [f32; 7] = [0.65, 0.8, 1.0, 1.25, 1.5, 1.75, 2.0];

impl Browser {
    fn icon_scale(&self) -> f32 {
        ICON_SCALES[self.current().icon_zoom]
    }

    fn zoom_file_icons(&mut self, direction: isize, cx: &mut Context<Self>) {
        let tab = self.current_mut();
        let next = tab
            .icon_zoom
            .saturating_add_signed(direction)
            .min(ICON_SCALES.len() - 1);
        if next != tab.icon_zoom {
            // Keep the first visible item in view when the grid reflows.
            let scroll = tab.scroll.0.borrow();
            if let Some(size) = scroll
                .last_item_size
                .filter(|size| size.item.height > px(0.))
            {
                let top_row = (-scroll.base_handle.offset().y / size.item.height) as usize;
                tab.zoom_anchor = Some(top_row * tab.columns.max(1));
            }
            tab.icon_zoom = next;
            cx.notify();
        }
    }

    fn row_height(&self, cx: &App) -> f32 {
        let base: f32 = if self.current().recursive {
            46.
        } else if cx.global::<Settings>().compact {
            34.
        } else {
            42.
        };
        base.max(30. * self.icon_scale() + 4.)
    }
    fn tab_bar(&self, t: Palette, window: &Window, cx: &mut Context<Self>) -> Div {
        let n = self.tabs.len();
        let available = f32::from(window.viewport_size().width) - 196.;
        let width = if self.split {
            (available - 1.) / 2.
        } else {
            available
        };
        let capacity = (((width - 144.) / 154.) as usize).max(1);
        let overflow = n > capacity;
        let start = self
            .active
            .saturating_sub(capacity / 2)
            .min(n.saturating_sub(capacity));
        let mut strip = row()
            .h(px(48.))
            .flex_shrink_0()
            .px_3()
            .gap_1()
            .bg(rgb(t.rail));
        if overflow {
            strip = strip.child(
                control(t, "previous-tab")
                    .px_1()
                    .child(icon("M15 5L8 12L15 19", t.muted))
                    .on_click(cx.listener(|s, _, _, cx| s.cycle_tab(true, cx))),
            );
        }
        for (i, tab) in self.tabs.iter().enumerate().skip(start).take(capacity) {
            let active = i == self.active;
            let path = tab.history.current();
            let name = display_path(path, cx)
                .file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy()
                .into_owned();
            let name = match &tab.group {
                Some(group) => format!("{} · {name}", group.chars().take(10).collect::<String>()),
                None => name,
            };
            let label = row()
                .id(("tab", tab.id))
                .debug_selector(|| format!("tab-{i}"))
                .cursor_pointer()
                .h_full()
                .flex_1()
                .min_w_0()
                .pl_2()
                .gap_2()
                .child(icon(FOLDER, if active { t.accent } else { t.muted }).size(px(16.)))
                .child(div().truncate().min_w_0().child(name))
                .on_click(cx.listener(move |s, _, _, cx| s.activate_tab(i, cx)));
            let close = row()
                .id(("close", tab.id))
                .debug_selector(|| format!("close-{i}"))
                .size(px(23.))
                .flex_shrink_0()
                .rounded_md()
                .justify_center()
                .cursor_pointer()
                .hover(|el| el.bg(rgb(t.line)))
                .child(icon("M6 6L18 18M6 18L18 6", t.muted).size(px(14.)))
                .on_click(cx.listener(move |s, _, _, cx| s.close_tab(i, cx)));
            strip = strip.child(
                row()
                    .w(px(181.))
                    .min_w_0()
                    .h(px(34.))
                    .pr_1()
                    .gap_1()
                    .rounded_lg()
                    .text_color(rgb(if active { t.text } else { t.muted }))
                    .when(active, |el| {
                        el.bg(rgb(t.surface)).font_weight(FontWeight::SEMIBOLD)
                    })
                    .when(!active, |el| el.hover(|el| el.bg(rgb(t.hover))))
                    .child(label)
                    .when(n > 1, |el| el.child(close)),
            );
        }
        if overflow {
            strip = strip.child(
                control(t, "next-tab")
                    .px_1()
                    .child(icon("M9 5L16 12L9 19", t.muted))
                    .on_click(cx.listener(|s, _, _, cx| s.cycle_tab(false, cx))),
            );
        }
        strip.child(
            control(t, "new-tab")
                .px_2()
                .flex_shrink_0()
                .child(icon("M12 5V19M5 12H19", t.text))
                .on_click(cx.listener(|s, _, _, cx| {
                    s.new_tab(s.current().history.current().to_owned(), cx)
                })),
        )
    }
    fn saved_section(&self, section: Section, t: Palette, cx: &mut Context<Self>) -> Div {
        let (title, shape, color, action) = match section {
            Section::Favorites => ("Favorites", STAR, 0xe8a338, "favorite-selection"),
            Section::Bookmarks => ("Bookmarks", BOOKMARK, t.blue, "bookmark-view"),
            Section::Recent => ("Recent files", CLOCK, t.mint, "clear-recents"),
        };
        let library = cx.global::<Library>();
        let items = library.items(section);
        let collapsed = library.collapsed[section as usize];
        let recent = section == Section::Recent;
        let header = row()
            .h(px(32.))
            .px_1()
            .child(
                row()
                    .id(title)
                    .debug_selector(move || title.into())
                    .flex_1()
                    .cursor_pointer()
                    .text_xs()
                    .text_color(rgb(t.muted))
                    .font_weight(FontWeight::SEMIBOLD)
                    .hover(move |el| el.text_color(rgb(t.text)))
                    .child(icon(shape, color).size(px(15.)))
                    .child(title)
                    .child(
                        icon(
                            if collapsed {
                                "M9 6L15 12L9 18"
                            } else {
                                "M6 9L12 15L18 9"
                            },
                            t.muted,
                        )
                        .size(px(12.)),
                    )
                    .on_click(cx.listener(move |_, _, _, cx| {
                        let state = &mut cx.global_mut::<Library>().collapsed[section as usize];
                        *state = !*state;
                    })),
            )
            .when(!recent || !items.is_empty(), |el| {
                el.child(
                    control(t, action)
                        .px_1()
                        .h(px(24.))
                        .text_xs()
                        .text_color(rgb(t.muted))
                        .when(recent, |el| el.child("Clear"))
                        .when(!recent, |el| {
                            el.child(icon("M5 12H19M12 5V19", t.muted).size(px(16.)))
                        })
                        .on_click(cx.listener(move |s, _, _, cx| match section {
                            Section::Favorites => s.toggle_favorites(cx),
                            Section::Bookmarks => s.toggle_bookmark(cx),
                            Section::Recent => cx.global_mut::<Library>().clear_recent(),
                        })),
                )
            });
        let mut group = div().mb_1().child(header);
        if collapsed {
            return group;
        }
        const PREVIEW_COUNT: usize = 4;
        let expanded = library.show_all_recent;
        let visible = if recent && !expanded {
            PREVIEW_COUNT
        } else {
            items.len()
        };
        for (i, entry) in items.iter().take(visible).enumerate() {
            let target = entry.clone();
            let remove = entry.clone();
            let active = entry.folder
                && entry.path == self.current().history.current()
                && (section != Section::Bookmarks || entry == &Saved::bookmark(self.current()));
            let file_icon = if entry.recursive || !entry.query.is_empty() {
                SEARCH
            } else if entry.folder {
                FOLDER
            } else {
                FILE
            };
            let parent = entry
                .path
                .parent()
                .map(|p| p.display().to_string())
                .unwrap_or_default();
            group = group.child(
                row()
                    .rounded_md()
                    .px_1()
                    .gap_1()
                    .when(active, |el| el.bg(rgb(t.active)))
                    .child(
                        row()
                            .id((title, i))
                            .debug_selector(move || format!("{title}-{i}"))
                            .h(px(43.))
                            .flex_1()
                            .min_w_0()
                            .rounded_md()
                            .cursor_pointer()
                            .hover(move |el| el.bg(rgb(t.hover)))
                            .child(
                                icon(file_icon, if active { t.accent } else { t.muted })
                                    .size(px(15.)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_xs()
                                    .child(div().truncate().child(entry.name()))
                                    .child(div().truncate().text_color(rgb(t.muted)).child(parent)),
                            )
                            .on_click(cx.listener(move |s, e: &ClickEvent, w, cx| {
                                w.focus(&s.focus, cx);
                                s.open_saved(
                                    section,
                                    &target,
                                    e.modifiers().control || e.modifiers().platform,
                                    cx,
                                );
                            })),
                    )
                    .child(
                        div()
                            .id((action, i))
                            .debug_selector(move || format!("remove-{title}-{i}"))
                            .size(px(19.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .rounded_md()
                            .hover(move |el| el.bg(rgb(t.hover)))
                            .child(icon("M6 6L18 18M6 18L18 6", t.muted).size(px(13.)))
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.global_mut::<Library>().remove(section, &remove)
                            })),
                    ),
            );
        }
        if recent && items.len() > PREVIEW_COUNT {
            group = group.child(
                control(t, "more-recent")
                    .text_xs()
                    .text_color(rgb(t.accent))
                    .child(if expanded {
                        "Show less".to_owned()
                    } else {
                        format!("Show all {}", items.len())
                    })
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.global_mut::<Library>().show_all_recent = !expanded
                    })),
            );
        }
        group
    }

    fn drive_section(&self, t: Palette, cx: &mut Context<Self>) -> Div {
        let current = self.current().history.current();
        div()
            .when(!self.drives.is_empty(), |el| {
                el.child(
                    div()
                        .px_3()
                        .mt_2()
                        .mb_2()
                        .text_xs()
                        .text_color(rgb(t.muted))
                        .child("DRIVES"),
                )
            })
            .children(self.drives.iter().enumerate().map(|(i, drive)| {
                let root = drive.root.clone();
                let active = current.starts_with(&root);
                let card = row()
                    .id(("drive", i))
                    .debug_selector(move || format!("drive-{i}"))
                    .px_1()
                    .py_2()
                    .gap_2()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(move |el| el.bg(rgb(t.hover)))
                    .when(active, |el| el.bg(rgb(t.active)))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .text_xs()
                            .child(div().truncate().child(drive.label.clone()))
                            .when_some(drive.space, |el, (free, total)| {
                                let used = 1.0 - free as f32 / total as f32;
                                el.child(
                                    div().mt_1().h(px(3.)).rounded_full().bg(rgb(t.line)).child(
                                        div()
                                            .h_full()
                                            .w(relative(used))
                                            .rounded_full()
                                            .bg(rgb(if used >= 0.9 { t.error } else { t.accent })),
                                    ),
                                )
                                .child(
                                    div().mt_1().text_color(rgb(t.muted)).child(format!(
                                        "{} free of {}",
                                        bytes(free),
                                        bytes(total)
                                    )),
                                )
                            }),
                    )
                    .on_click(cx.listener(move |s, event: &ClickEvent, window, cx| {
                        window.focus(&s.focus, cx);
                        if event.modifiers().control || event.modifiers().platform {
                            s.new_tab(root.clone(), cx)
                        } else {
                            s.visit(root.clone(), cx)
                        }
                    }));
                div()
                    .child(
                        row()
                            .gap_1()
                            .child(self.tree_toggle(&drive.root, t, cx))
                            .child(card.flex_1().min_w_0()),
                    )
                    .child(self.tree_children(&drive.root, 0, t, cx))
            }))
    }

    pub(super) fn sidebar(&self, t: Palette, cx: &mut Context<Self>) -> Div {
        let dark = self.theme == Theme::Dark;
        let root = self.current().history.current().ancestors().last().unwrap();
        let locations = self
            .places
            .iter()
            .map(|(name, path)| (*name, path.as_path()))
            .chain([("Root", root)]);
        let places = div()
            .id("places")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .when_some(cx.global::<Library>().warning.clone(), |el, message| {
                el.child(div().text_color(rgb(t.error)).text_xs().child(message))
            });
        let places = places
            .child(
                control(t, "this-pc")
                    .child(icon("M3 4H21V16H3ZM12 16V20M7 20H17", t.accent))
                    .child("This PC")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(PaneEvent::ThisPc))),
            )
            .child(
                control(t, "instant-search")
                    .child(icon(SEARCH, t.accent))
                    .child("Instant Search")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(PaneEvent::InstantSearch))),
            )
            .child(self.drive_section(t, cx));
        let lib = cx.global::<Library>();
        let heading = |label: &'static str| {
            div()
                .mt_3()
                .mb_1()
                .px_3()
                .text_xs()
                .text_color(rgb(t.muted))
                .child(label)
        };
        let places = places
            .when(!lib.smart.is_empty(), |s| s.child(heading("SMART FOLDERS")))
            .children(lib.smart.iter().enumerate().map(|(i, (name, query))| {
                let query = query.clone();
                let key = name.clone();
                row()
                    .child(
                        row()
                            .id(("smart", i))
                            .debug_selector(move || format!("smart-{i}"))
                            .flex_1()
                            .min_w_0()
                            .rounded_md()
                            .px_3()
                            .h(px(32.))
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(t.hover)))
                            .child(icon(SEARCH, t.purple))
                            .child(div().truncate().child(name.clone()))
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(PaneEvent::Smart(query.clone()))
                            })),
                    )
                    .child(
                        div()
                            .id(("remove-smart", i))
                            .debug_selector(move || format!("remove-smart-{i}"))
                            .px_2()
                            .cursor_pointer()
                            .text_color(rgb(t.muted))
                            .hover(move |s| s.text_color(rgb(t.error)))
                            .child("×")
                            .on_click(cx.listener(move |_, _, _, cx| {
                                let lib = cx.global_mut::<Library>();
                                lib.smart.retain(|(name, _)| name != &key);
                                lib.save();
                            })),
                    )
            }))
            .when(!lib.tags.is_empty(), |s| s.child(heading("TAGS")))
            .children(lib.tags.iter().enumerate().map(|(i, tag)| {
                let query = format!("tag:{}", tag.name);
                row()
                    .id(("tag", i))
                    .debug_selector(move || format!("tag-{i}"))
                    .rounded_md()
                    .px_3()
                    .h(px(32.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(t.hover)))
                    .child(div().size(px(10.)).rounded_full().bg(rgb(tag.color)))
                    .child(div().flex_1().truncate().child(tag.name.clone()))
                    .on_click(
                        cx.listener(move |_, _, _, cx| cx.emit(PaneEvent::Smart(query.clone()))),
                    )
            }));
        let places = places
            .child(self.saved_section(Section::Favorites, t, cx))
            .child(self.saved_section(Section::Bookmarks, t, cx))
            .child(self.saved_section(Section::Recent, t, cx))
            .child(
                control(t, "share")
                    .flex_shrink_0()
                    .child(icon("M4 12H18M12 6L18 12L12 18M4 5V19", t.accent))
                    .child("FilePika Connect")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(PaneEvent::Share(None))))
                    .on_drop(cx.listener(|_, drag: &FileDrag, _, cx| {
                        cx.stop_propagation();
                        if let Some(paths) = drag.paths() {
                            cx.emit(PaneEvent::Share(Some(paths)));
                        }
                    }))
                    .on_drop(cx.listener(|_, drag: &ExternalPaths, _, cx| {
                        cx.stop_propagation();
                        cx.emit(PaneEvent::Share(Some(drag.paths().to_vec())));
                    })),
            )
            .child(
                control(t, "recovery-center")
                    .child(icon(CLOCK, t.mint))
                    .child("Recovery Center")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(PaneEvent::Recovery))),
            )
            .child(
                control(t, "file-history")
                    .child(icon(CLOCK, t.blue))
                    .child("File History")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(PaneEvent::FileHistory))),
            )
            .child(
                control(t, "automation")
                    .child(icon("M13 2L4 14H11L10 22L20 9H13Z", t.mint))
                    .child("Automation Rules")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(PaneEvent::Automation))),
            )
            .child(
                div()
                    .mt_3()
                    .text_xs()
                    .text_color(rgb(t.muted))
                    .px_3()
                    .mb_2()
                    .child("PLACES"),
            )
            .children(locations.map(|(name, path)| {
                let path = path.to_owned();
                let active = self.current().history.current() == path;
                let i = [
                    "Home",
                    "Desktop",
                    "Documents",
                    "Downloads",
                    "Pictures",
                    "Music",
                    "Videos",
                    "Root",
                ]
                .iter()
                .position(|label| *label == name)
                .unwrap_or(0);
                control(t, name)
                    .mb_1()
                    .h(px(38.))
                    .gap_3()
                    .when(active, |s| {
                        s.bg(rgb(t.active))
                            .text_color(rgb(t.accent))
                            .font_weight(FontWeight::SEMIBOLD)
                    })
                    .child(icon(
                        PLACE_ICONS[i],
                        if active { t.accent } else { t.muted },
                    ))
                    .child(name)
                    .on_click(cx.listener(move |s, event: &ClickEvent, _, cx| {
                        if event.modifiers().control || event.modifiers().platform {
                            s.new_tab(path.clone(), cx)
                        } else {
                            s.visit(path.clone(), cx)
                        }
                    }))
            }));
        div()
            .flex()
            .flex_col()
            .h_full()
            .w(px(196.))
            .flex_shrink_0()
            .px_3()
            .bg(rgb(t.rail))
            .border_r_1()
            .border_color(rgb(t.line))
            .child(
                row()
                    .h(px(76.))
                    .px_2()
                    .gap_3()
                    .text_xl()
                    .font_weight(FontWeight::BOLD)
                    .child(img(mascot()).size(px(38.)).flex_shrink_0())
                    .child("FilePika"),
            )
            .child(places)
            .child(control(t,"network").flex_shrink_0()
                .child(icon("M4 4H20V11H4ZM8 8H9M12 11V16M4 16H20M4 16V20M20 16V20M12 16V20",t.accent))
                .child("Network & Cloud")
                .on_click(cx.listener(|_,_,_,cx|cx.emit(PaneEvent::Network))))
            .child(
                control(t, "split")
                    .flex_shrink_0()
                    .when(self.split, |el| el.bg(rgb(t.active)))
                    .child(icon("M3 4H21V20H3ZM12 4V20", t.accent))
                    .child(if self.split {
                        "Single pane"
                    } else {
                        "Dual pane"
                    })
                    .child(
                        div()
                            .flex_1()
                            .text_right()
                            .text_xs()
                            .text_color(rgb(t.muted))
                            .child("F6"),
                    )
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(PaneEvent::Toggle))),
            )
            .child(
                control(t, "choose")
                    .mt_2()
                    .mb_3()
                    .bg(rgb(t.surface))
                    .border_1()
                    .border_color(rgb(t.line))
                    .child(icon("M12 4V20M4 12H20", t.accent))
                    .child("Open folder…")
                    .on_click(cx.listener(|s, _, _, cx| s.choose(cx))),
            )
            .child(
                div().border_t_1().border_color(rgb(t.line)).py_2()
                .child(control(t,"settings").gap_3().child(icon("M4 6H9M13 6H20M4 12H14M18 12H20M4 18H6M10 18H20M9 4V8H13V4ZM14 10V14H18V10ZM6 16V20H10V16Z",t.accent)).child("Settings").on_click(cx.listener(|_,_,_,cx|cx.emit(PaneEvent::Settings))))
                .child(
                    control(t, "theme")
                        .gap_3()
                        .child(icon(if dark { SUN } else { MOON }, t.accent))
                        .child(if dark { "Light mode" } else { "Dark mode" })
                        .on_click(cx.listener(|s, _, _, cx| s.toggle_theme(cx))),
                ),
            )
    }

    fn toolbar(&self, t: Palette, cx: &mut Context<Self>) -> Div {
        let mut bar = row()
            .h(px(60.))
            .px_4()
            .gap_1()
            .flex_shrink_0()
            .border_b_1()
            .border_color(rgb(t.line));
        for (id, shape, delta) in [
            ("back", "M15 5L8 12L15 19", -1),
            ("forward", "M9 5L16 12L9 19", 1),
        ] {
            let enabled = self.current().history.can_step(delta);
            bar = bar.child(
                control(t, id)
                    .px_2()
                    .child(icon(shape, t.text))
                    .when(!enabled, |s| s.opacity(0.35).cursor_default())
                    .when(enabled, |el| {
                        el.on_click(cx.listener(move |s, _, _, cx| s.step(delta, cx)))
                    }),
            );
        }
        let path = self.current().history.current();
        let mut trail = row().flex_1().min_w_0().overflow_hidden().mx_2().gap_1();
        let mounted = archive_source(path, cx).is_some();
        let mut parts = path
            .ancestors()
            .take_while(|p| !mounted || archive_source(p, cx).is_some())
            .take(if self.split { 1 } else { 3 })
            .collect::<Vec<_>>();
        parts.reverse();
        for (i, part) in parts.into_iter().enumerate() {
            let dest = part.to_owned();
            let label = display_path(part, cx)
                .file_name()
                .unwrap_or(part.as_os_str())
                .to_string_lossy()
                .into_owned();
            if i != 0 {
                trail = trail.child(icon("M9 6L15 12L9 18", t.muted).size(px(13.)))
            }
            trail = trail.child(
                row()
                    .id(("crumb", i))
                    .debug_selector(|| format!("crumb-{i}"))
                    .min_w_0()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .text_color(rgb(if part == path { t.text } else { t.muted }))
                    .when(part != path, |el| {
                        el.cursor_pointer()
                            .hover(|el| el.bg(rgb(t.hover)))
                            .on_click(cx.listener(move |s, _, _, cx| s.visit(dest.clone(), cx)))
                    })
                    .child(div().min_w_0().truncate().child(label)),
            );
        }
        bar.child(
            control(t, "up")
                .px_2()
                .child(icon("M12 21V3M5 10L12 3L19 10", t.text))
                .on_click(cx.listener(|s, _, _, cx| s.up(cx))),
        )
        .child(trail)
        .child({
            let saved = cx
                .global::<Library>()
                .items(Section::Bookmarks)
                .contains(&Saved::bookmark(self.current()));
            control(t, "bookmark")
                .px_2()
                .when(saved, |el| el.bg(rgb(t.active)))
                .child(icon(BOOKMARK, if saved { t.accent } else { t.muted }))
                .on_click(cx.listener(|s, _, _, cx| s.toggle_bookmark(cx)))
        })
        .child(
            control(t, "refresh")
                .px_2()
                .child(icon("M20 10A8 8 0 1 0 19 16M20 4V10H14", t.muted))
                .on_click(cx.listener(|s, _, _, cx| s.refresh(cx))),
        )
    }

    fn preview_panel(&mut self, side: bool, cx: &mut Context<Self>) -> Div {
        use preview::Content;
        let t = cx.global::<Settings>().palette();
        let mut panel = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .bg(rgb(t.rail))
            .rounded_lg()
            .mx_2()
            .p_3()
            .gap_2()
            .overflow_hidden()
            .when(side, |el| el.w(px(296.)).h_full())
            .when(!side, |el| el.h(relative(0.43)))
            .child(
                row()
                    .justify_between()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(t.muted))
                            .child("Preview"),
                    )
                    .child(
                        control(t, "close-preview")
                            .h(px(24.))
                            .px_1()
                            .child(icon("M6 6L18 18M6 18L18 6", t.muted))
                            .on_click(cx.listener(|s, _, _, cx| s.toggle_preview(cx))),
                    ),
            );
        let tab = self.current();
        if tab.marked.len() > 1 {
            let mut folders = 0;
            let mut size = 0u64;
            for &i in &tab.marked {
                let e = &tab.listing.entries[tab.visible[i]];
                folders += usize::from(e.folder);
                size = size.saturating_add(e.size.unwrap_or_default());
            }
            return panel.child(format!("{} selected", tab.marked.len())).child(
                div().text_xs().text_color(rgb(t.muted)).child(format!(
                    "{} files · {folders} folders · {} in files",
                    tab.marked.len() - folders,
                    bytes(size)
                )),
            );
        }
        let Some(i) = tab.selected else {
            return panel.child(
                div()
                    .text_color(rgb(t.muted))
                    .child("Select a file to preview it."),
            );
        };
        let content = self.content(i, true, cx);
        let tab = self.current();
        let e = &tab.listing.entries[tab.visible[i]];
        let kind = if e.folder {
            "Folder".to_string()
        } else {
            e.path
                .extension()
                .map(|s| s.to_string_lossy().to_uppercase())
                .unwrap_or_else(|| "File".into())
        };
        let mut meta = kind;
        if let Some(n) = e.size {
            meta.push_str(&format!("  ·  {}", bytes(n)));
        }
        let mut body = div()
            .id(("preview-body", tab.visible[i]))
            .debug_selector(|| "preview-body".into())
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .text_sm();
        body = match content {
            Some(Content::Picture(image, w, h)) => {
                meta.push_str(&format!("  ·  {w} × {h}"));
                body.child(img(image).size_full().object_fit(ObjectFit::Contain))
            }
            Some(Content::Text(text, cut)) => {
                if cut {
                    meta.push_str("  ·  First 8 KiB");
                }
                body.child(div().text_xs().child(if text.is_empty() {
                    "Empty file".to_string()
                } else {
                    text.to_string()
                }))
            }
            Some(Content::Unavailable) => {
                body.child(div().text_color(rgb(t.muted)).child(if e.folder {
                    "Folder"
                } else {
                    "Preview unavailable"
                }))
            }
            None => body.child("Loading…"),
        };
        panel = panel
            .child(
                div()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(e.name.clone()),
            )
            .child(div().text_xs().text_color(rgb(t.muted)).child(meta));
        panel.child(body)
    }

    fn item(&mut self, i: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        let thumbnail = self.content(i, false, cx);
        let grid = self.current().grid;
        let scale = self.icon_scale();
        let t = cx.global::<Settings>().palette();
        let item = &self.current().listing.entries[self.current().visible[i]];
        let kind = if item.folder {
            "Folder".to_owned()
        } else {
            item.path
                .extension()
                .map(|s| s.to_string_lossy().to_uppercase())
                .unwrap_or_else(|| "File".into())
        };
        let (shape, color) = match kind.as_str() {
            "Folder" => (FOLDER, 0xf28a42),
            "PNG" | "JPG" | "JPEG" | "GIF" | "WEBP" | "SVG" => (PLACE_ICONS[4], t.purple),
            "WAV" | "FLAC" | "MP3" => (PLACE_ICONS[5], t.mint),
            "MOV" | "MP4" | "MKV" => (PLACE_ICONS[6], t.purple),
            "JS" | "TS" | "RS" | "HTML" | "CSS" | "PY" => {
                ("M8 6L2 12L8 18M16 6L22 12L16 18M14 3L10 21", t.mint)
            }
            _ => (FILE, t.blue),
        };
        let selected = self.current().marked.contains(&i);
        let source = cx.entity();
        let destination = item.path.clone();
        let external_destination = destination.clone();
        let visual = match thumbnail {
            Some(preview::Content::Picture(image, ..)) => img(image)
                .w(px(if grid { 106. } else { 30. } * scale))
                .h(px(if grid { 78. } else { 30. } * scale))
                .object_fit(ObjectFit::Contain)
                .rounded_md()
                .flex_shrink_0()
                .into_any_element(),
            _ => icon(shape, color)
                .size(px(if grid { 46. } else { 20. } * scale))
                .into_any_element(),
        };
        let mut name = div()
            .min_w_0()
            .when(item.hidden, |el| el.text_color(rgb(t.muted)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .when(grid, |s| s.justify_center())
                    .children(
                        cx.global::<Library>()
                            .tags
                            .iter()
                            .filter(|tag| tag.paths.contains(&item.path))
                            .take(3)
                            .map(|tag| {
                                div()
                                    .size(px(8.))
                                    .flex_shrink_0()
                                    .rounded_full()
                                    .bg(rgb(tag.color))
                            }),
                    )
                    .when_some(self.git_badges.get(&item.path).copied(), |el, label| {
                        el.child(
                            div()
                                .text_xs()
                                .flex_shrink_0()
                                .text_color(rgb(match label {
                                    "Staged" => t.mint,
                                    "Conflict" | "Deleted" => t.error,
                                    "Ignored" => t.muted,
                                    "New" => t.blue,
                                    _ => t.accent,
                                }))
                                .child(label),
                        )
                    })
                    .child(div().truncate().child(item.name.clone())),
            );
        if self.current().recursive
            && let Some(parent) = item.path.parent()
            && let Ok(relative) = parent.strip_prefix(self.current().history.current())
            && !relative.as_os_str().is_empty()
        {
            name = name.child(
                div()
                    .text_xs()
                    .truncate()
                    .text_color(rgb(t.muted))
                    .child(relative.display().to_string()),
            );
        }
        row()
            .id(("entry", i))
            .debug_selector(|| format!("row-{i}"))
            .rounded_md()
            .when(grid, |el| {
                el.flex_col()
                    .justify_center()
                    .gap_1()
                    .px_2()
                    .h(px(48. + 80. * scale))
                    .w(relative(1. / self.current().columns as f32))
                    .border_1()
                    .border_color(rgb(if selected { t.accent } else { t.canvas }))
            })
            .when(!grid, |el| el.w_full().h(px(self.row_height(cx))).px_3())
            .when(selected, |el| el.bg(rgb(t.active)))
            .when(!selected, |el| el.hover(|el| el.bg(rgb(t.hover))))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .flex_shrink_0()
                    .when(grid, |el| el.h(px(80. * scale)).w_full().overflow_hidden())
                    .when(!grid, |el| el.w(px(30. * scale)))
                    .child(visual),
            )
            .child(
                name.when(grid, |el| el.w_full().text_center().text_xs())
                    .when(!grid, |el| el.flex_1()),
            )
            .when(!grid && !self.split && !self.current().preview, |el| {
                el.child(
                    div()
                        .w(px(90.))
                        .truncate()
                        .text_xs()
                        .text_color(rgb(t.muted))
                        .child(kind),
                )
            })
            .when(!grid && !self.split && !self.current().preview, |el| {
                el.child(
                    div().w(px(108.)).text_xs().text_color(rgb(t.muted)).child(
                        item.modified
                            .and_then(filepika_core::search::local_date)
                            .map(|d| d.to_string())
                            .unwrap_or_default(),
                    ),
                )
            })
            .when(!grid, |el| {
                el.child(
                    div()
                        .w(px(92.))
                        .text_right()
                        .text_color(rgb(t.muted))
                        .child(item.size.map(bytes).unwrap_or_default()),
                )
            })
            .on_drag(FileDrag(Default::default()), move |drag, offset, _, cx| {
                let paths = source.update(cx, |s, cx| {
                    if !s.current().marked.contains(&i) {
                        s.current_mut().select(i, false, false);
                        cx.notify();
                    }
                    FileDragPaths::new(
                        s.current()
                            .selected_entries()
                            .into_iter()
                            .map(|e| (e.path.clone(), e.folder)),
                    )
                });
                let count = paths.entries().len();
                let _ = drag.0.set(paths);
                cx.new(|_| DragBadge { count, offset })
            })
            .external_drag_payload(|drag: &FileDrag, _, _| {
                drag.0.get().cloned().map(ExternalDragPayload::Files)
            })
            .when(item.folder, |el| {
                el.drag_over::<ExternalPaths>(move |style, _, _, _| {
                    style
                        .bg(rgb(t.active))
                        .border_1()
                        .border_color(rgb(t.accent))
                })
                .on_drop(cx.listener(move |_, paths: &ExternalPaths, _, cx| {
                    cx.stop_propagation();
                    cx.emit(PaneEvent::Import(
                        paths.paths().to_vec(),
                        external_destination.clone(),
                    ));
                }))
                .drag_over::<FileDrag>(move |style, _, _, _| {
                    style
                        .bg(rgb(t.active))
                        .border_1()
                        .border_color(rgb(t.accent))
                })
                .on_drop(cx.listener(move |_, drag: &FileDrag, w, cx| {
                    drag.drop_into(destination.clone(), w, cx)
                }))
            })
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |s, _, _, cx| s.open_folder_tab(i, cx)),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |s, e: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if !s.current().marked.contains(&i) {
                        s.current_mut().select(i, false, false);
                    }
                    cx.emit(PaneEvent::Menu(e.position));
                    cx.notify();
                }),
            )
            .on_click(cx.listener(move |s, event: &ClickEvent, window, cx| {
                window.focus(&s.focus, cx);
                let m = event.modifiers();
                if m.alt && s.current().listing.entries[s.current().visible[i]].folder {
                    cx.emit(PaneEvent::OpenOther(
                        s.current().listing.entries[s.current().visible[i]]
                            .path
                            .clone(),
                    ));
                    return;
                }
                let toggle = m.control || m.platform;
                let activate = !toggle
                    && !m.shift
                    && s.current().selected == Some(i)
                    && event.click_count() == 2;
                s.current_mut().select(i, toggle, m.shift);
                if activate {
                    s.open(i, cx)
                }
                cx.notify();
            }))
    }
}
pub(crate) struct FileDrag(std::cell::OnceCell<FileDragPaths>);
struct DragBadge {
    count: usize,
    offset: Point<Pixels>,
}

impl Render for DragBadge {
    fn render(&mut self, w: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let action = if w.modifiers().shift { "Move" } else { "Copy" };
        div()
            .pl(self.offset.x + px(12.))
            .pt(self.offset.y + px(12.))
            .child(
                div()
                    .px_3()
                    .py_1()
                    .rounded_md()
                    .bg(rgb(0x2859bd))
                    .text_color(rgb(0xffffff))
                    .child(format!("{action} · {}", self.count)),
            )
    }
}

impl FileDrag {
    pub(crate) fn paths(&self) -> Option<Vec<PathBuf>> {
        Some(
            self.0
                .get()?
                .entries()
                .iter()
                .map(|(p, _)| p.clone())
                .collect(),
        )
    }
    fn drop_into(&self, destination: PathBuf, w: &Window, cx: &mut Context<Browser>) {
        cx.stop_propagation();
        if let Some(paths) = self.paths() {
            cx.emit(PaneEvent::DropFiles {
                paths,
                destination,
                moving: w.modifiers().shift,
            })
        }
    }
}
impl Render for Browser {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.global::<Settings>().palette();
        let grid = self.current().grid;
        let scale = self.icon_scale();
        let grid_row_height = 52. + 80. * scale;
        let preview = self.current().preview;
        let pane_width = if self.split {
            window.viewport_size().width / 2.
        } else {
            window.viewport_size().width - px(196.)
        };
        let side = pane_width >= px(680.);
        let available = pane_width - px(if preview && side { 344. } else { 32. });
        let columns = if grid {
            ((available / px(28. + 106. * scale)) as usize).max(1)
        } else {
            1
        };
        if self.current().columns != columns {
            let tab = self.current_mut();
            tab.columns = columns;
            tab.scroll = UniformListScrollHandle::new();
            if let Some(i) = tab.selected {
                tab.scroll
                    .scroll_to_item(i / columns, ScrollStrategy::Nearest);
            }
        }
        let tab = self.current_mut();
        if let Some(anchor) = tab.zoom_anchor.take()
            && !tab.visible.is_empty()
        {
            let row = anchor.min(tab.visible.len() - 1) / columns;
            tab.scroll.scroll_to_item_strict(row, ScrollStrategy::Top);
        }
        // Keep at least one viewport cached, even on a large display.
        self.media.thumb_limit = columns
            * ((window.viewport_size().height
                / px(if grid {
                    grid_row_height
                } else {
                    self.row_height(cx)
                })) as usize
                + 6);
        let panel = preview.then(|| self.preview_panel(side, cx));
        let path = self.current().history.current();
        let title = display_path(path, cx)
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .into_owned();
        let recursive = self.current().recursive;
        let message = if recursive && self.current().busy {
            "Searching subfolders…"
        } else if recursive && self.current().query.trim().is_empty() {
            "Type a name or filter to search"
        } else if recursive && self.current().error.is_some() {
            "Check the search filters"
        } else if self.current().busy {
            "Loading…"
        } else if self.current().error.is_some() {
            "Unable to show folder"
        } else if self.current().query.is_empty() {
            "No visible items"
        } else {
            "No matching files"
        };
        let total = self.current().visible.len();
        let mut count = match total {
            1 => "1 item".to_owned(),
            _ => format!("{total} items"),
        };
        if recursive && self.current().busy {
            count.push_str(" · Searching…");
        }
        if recursive && total == LIMIT {
            count.push_str(" · Limit reached");
        }
        if self.current().listing.skipped > 0 {
            count += &format!("   ·   {} skipped", self.current().listing.skipped)
        }
        let wide = !self.split && window.viewport_size().width > px(880.);
        let filter = row()
            .id("filter")
            .debug_selector(|| "filter".into())
            .px_3()
            .h(px(36.))
            .w(px(if wide { 206. } else { 150. }))
            .when(recursive, |el| el.flex_1().min_w_0())
            .when(self.split, |el| el.flex_1().min_w_0())
            .bg(rgb(t.surface))
            .rounded_lg()
            .border_1()
            .border_color(rgb(if self.current().query.is_empty() {
                t.line
            } else {
                t.accent
            }))
            .cursor_text()
            .on_click(cx.listener(|s, _, w, cx| w.focus(&s.focus, cx)))
            .child(icon(SEARCH, t.muted))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(rgb(if self.current().query.is_empty() {
                        t.muted
                    } else {
                        t.text
                    }))
                    .child(if self.current().query.is_empty() {
                        if recursive {
                            "Search subfolders"
                        } else {
                            "Type to filter"
                        }
                        .to_owned()
                    } else {
                        let query = &self.current().query;
                        let max_chars = if self.split {
                            16
                        } else if recursive {
                            38
                        } else {
                            22
                        };
                        if let Some((last, _)) = query.char_indices().rev().nth(max_chars) {
                            format!("…{}", &query[last..])
                        } else {
                            query.clone()
                        }
                    }),
            )
            .when(!self.current().query.is_empty(), |el| {
                el.child(
                    control(t, "clear")
                        .px_1()
                        .h(px(24.))
                        .child(icon("M6 6L18 18M6 18L18 6", t.text))
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.current_mut().query.clear();
                            s.filter(cx)
                        })),
                )
            });
        const DEEP_SEARCH: &str =
            "M3 4H9L12 7H21V12M3 4V20H10M17 13A3.5 3.5 0 1 0 17 20A3.5 3.5 0 1 0 17 13M20 19L23 22";
        let search_button = control(t, "recursive")
            .px_2()
            .when(recursive, |el| {
                el.bg(rgb(t.active)).text_color(rgb(t.accent))
            })
            .child(icon(
                DEEP_SEARCH,
                if recursive { t.accent } else { t.muted },
            ))
            .when(wide, |el| {
                el.text_xs()
                    .child(if recursive { "Exit search" } else { "Search" })
            })
            .on_click(cx.listener(|s, _, _, cx| s.toggle_search(cx)));
        let header = row()
            .h(px(68.))
            .flex_shrink_0()
            .px_5()
            .when(!self.split && !recursive, |el| {
                el.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_xl()
                        .font_weight(FontWeight::BOLD)
                        .child(title),
                )
            })
            .child(filter)
            .child(search_button)
            .child(
                control(t, "grid-toggle")
                    .px_2()
                    .child(icon(
                        if grid {
                            "M4 6H20M4 12H20M4 18H20"
                        } else {
                            "M3 3H10V10H3ZM14 3H21V10H14ZM3 14H10V21H3ZM14 14H21V21H14Z"
                        },
                        t.text,
                    ))
                    .when(wide, |el| {
                        el.text_xs().child(if grid { "List" } else { "Grid" })
                    })
                    .on_click(cx.listener(|s, _, _, cx| s.toggle_grid(cx))),
            )
            .child(
                control(t, "preview-toggle")
                    .px_2()
                    .when(preview, |el| el.bg(rgb(t.active)))
                    .child(icon(
                        "M3 4H21V20H3ZM14 4V20",
                        if preview { t.accent } else { t.text },
                    ))
                    .when(wide, |el| el.text_xs().child("Preview"))
                    .on_click(cx.listener(|s, _, _, cx| s.toggle_preview(cx))),
            )
            .child(
                control(t, "hidden")
                    .px_2()
                    .text_xs()
                    .when(self.current().hidden, |el| el.bg(rgb(t.active)))
                    .child(icon(
                        EYE,
                        if self.current().hidden {
                            t.accent
                        } else {
                            t.muted
                        },
                    ))
                    .when(!self.split, |el| {
                        el.child(if self.current().hidden {
                            "Hide hidden"
                        } else {
                            "Show hidden"
                        })
                    })
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.current_mut().hidden = !s.current().hidden;
                        s.filter(cx)
                    })),
            );
        let hint = if self.split {
            "ext:pdf  size:>1mb  after:2026-01-01"
        } else {
            "Subfolders included   ·   ext:pdf,jpg   size:>1mb   after:2026-01-01   before:2027-01-01   ·   Esc to exit"
        };
        let search_help = div()
            .px_2()
            .pb_2()
            .text_xs()
            .text_color(rgb(t.muted))
            .child(hint);
        let sort_bar = row()
            .h(px(32.))
            .flex_shrink_0()
            .px_3()
            .rounded_md()
            .bg(rgb(t.surface))
            .text_xs()
            .text_color(rgb(t.muted))
            .children(
                [Sort::Name, Sort::Kind, Sort::Modified, Sort::Size]
                    .into_iter()
                    .map(|sort| {
                        let active = sort == self.current().sort;
                        let compact = grid || self.split || preview;
                        let arrow = if !active {
                            ""
                        } else if self.current().descending {
                            " ↓"
                        } else {
                            " ↑"
                        };
                        div()
                            .id(("sort", sort as usize))
                            .debug_selector(move || format!("sort-{}", sort.label()))
                            .cursor_pointer()
                            .hover(move |el| el.text_color(rgb(t.text)))
                            .when(active, |el| {
                                el.text_color(rgb(t.accent))
                                    .font_weight(FontWeight::SEMIBOLD)
                            })
                            .when(compact || sort == Sort::Name, |el| el.flex_1())
                            .when(!compact && sort != Sort::Name, |el| {
                                el.w(px(match sort {
                                    Sort::Kind => 90.,
                                    Sort::Modified => 108.,
                                    _ => 92.,
                                }))
                            })
                            .when(sort == Sort::Size, |el| el.text_right())
                            .child(format!("{}{arrow}", sort.label()))
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.current_mut().change_sort(sort);
                                cx.notify()
                            }))
                    }),
            );
        let table = div()
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|s, e: &MouseDownEvent, _, cx| {
                    s.current_mut().clear_selection();
                    cx.emit(PaneEvent::Menu(e.position));
                    cx.notify();
                }),
            )
            .on_drop(cx.listener(|s, paths: &ExternalPaths, _, cx| {
                cx.stop_propagation();
                cx.emit(PaneEvent::Import(
                    paths.paths().to_vec(),
                    s.current().history.current().to_owned(),
                ));
            }))
            .on_drop(cx.listener(|s, drag: &FileDrag, w, cx| {
                drag.drop_into(s.current().history.current().to_owned(), w, cx)
            }))
            .flex_1()
            .min_h_0()
            .px_3()
            .flex()
            .flex_col()
            .min_w_0()
            .when(recursive, |el| el.child(search_help))
            .when_some(
                archive_source(self.current().history.current(), cx),
                |el, path| {
                    el.child(
                        div()
                            .px_3()
                            .py_1()
                            .text_sm()
                            .truncate()
                            .text_color(rgb(t.accent))
                            .child(format!(
                                "{}  ·  Read-only archive  ·  Copy or drag files out",
                                path.file_name().unwrap_or_default().to_string_lossy()
                            )),
                    )
                },
            )
            .child(sort_bar)
            .when_some(self.current().error.clone(), |el, e| {
                el.child(div().px_3().py_2().text_color(rgb(t.error)).child(e))
            })
            .when(total == 0, |el| {
                el.child(
                    row()
                        .flex_1()
                        .justify_center()
                        .text_color(rgb(t.muted))
                        .child(message),
                )
            })
            .when(total > 0, |el| {
                el.child(
                    div()
                        .relative()
                        .flex()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .child(
                            uniform_list(
                                ("files", self.current().id),
                                total.div_ceil(columns),
                                cx.processor(move |s, range: Range<usize>, _, cx| {
                                    range
                                        .map(|r| {
                                            if grid {
                                                let first = r * columns;
                                                div()
                                                    .flex()
                                                    .w_full()
                                                    .h(px(grid_row_height))
                                                    .children(
                                                        (first..(first + columns).min(total))
                                                            .map(|i| s.item(i, cx)),
                                                    )
                                                    .into_any_element()
                                            } else {
                                                s.item(r, cx).into_any_element()
                                            }
                                        })
                                        .collect()
                                }),
                            )
                            .track_scroll(&self.current().scroll)
                            .flex_1()
                            .w_full(),
                        )
                        .child({
                            let zoom = cx.listener(|s, event: &ScrollEvent, _, cx| {
                                let delta = event.delta.pixel_delta(px(1.)).y;
                                s.zoom_file_icons(if delta > px(0.) { 1 } else { -1 }, cx);
                                cx.stop_propagation();
                            });
                            // Capture Ctrl+wheel before the list's normal scroll handler runs.
                            canvas(
                                |bounds, window, _| {
                                    window.insert_hitbox(bounds, HitboxBehavior::Normal)
                                },
                                move |_, hitbox, window, _| {
                                    window.on_mouse_event(
                                        move |event: &ScrollEvent, phase, window, cx| {
                                            if phase == DispatchPhase::Capture
                                                && event.control
                                                && event.source == ScrollSource::Pointer
                                                && event.delta.pixel_delta(px(1.)).y != px(0.)
                                                && hitbox.should_handle_scroll(window)
                                            {
                                                zoom(event, window, cx);
                                            }
                                        },
                                    );
                                },
                            )
                            .absolute()
                            .inset_0()
                        }),
                )
            });
        let footer = row()
            .px_5()
            .h(px(36.))
            .flex_shrink_0()
            .gap_3()
            .border_t_1()
            .border_color(rgb(t.line))
            .text_xs()
            .text_color(rgb(t.muted))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(path.display().to_string()),
            )
            .when(self.current().selected.is_some(), |el| {
                el.child(
                    div()
                        .text_color(rgb(t.accent))
                        .child(format!("{} selected", self.current().marked.len())),
                )
            })
            .child(count);
        let root = div();
        #[cfg(all(any(windows, target_os = "linux"), not(test)))]
        let root =
            root.on_drag_move::<FileDrag>(cx.listener(|s, e: &DragMoveEvent<FileDrag>, w, cx| {
                #[cfg(target_os = "linux")]
                if cx.compositor_name() != "X11" {
                    return;
                }
                let viewport = Bounds::new(Point::default(), w.viewport_size());
                if e.event.pressed_button == Some(MouseButton::Left)
                    && !viewport.contains(&e.event.position)
                    && let Some(paths) = e.drag(cx).paths()
                {
                    cx.stop_active_drag(w);
                    if let Err(err) = native::drag_out(paths) {
                        s.current_mut().error = Some(err.to_string());
                        cx.notify();
                    }
                }
            }));
        root.size_full()
            .flex()
            .bg(rgb(t.canvas))
            .text_color(rgb(t.text))
            .text_sm()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::keys))
            .when(!self.split, |el| el.child(self.sidebar(t, cx)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .h_full()
                    .child(self.tab_bar(t, window, cx))
                    .child(self.toolbar(t, cx))
                    .child(header)
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_h_0()
                            .min_w_0()
                            .when(!side, |el| el.flex_col())
                            .child(table)
                            .when_some(panel, |el, p| el.child(p)),
                    )
                    .child(footer),
            )
    }
}
#[cfg(test)]
mod tests {
    use super::bytes;
    #[test]
    fn binary_size_units() {
        assert_eq!(bytes(0), "0 B");
        assert_eq!(bytes(1023), "1023 B");
        assert_eq!(bytes(1536), "1.5 KiB");
        assert_eq!(bytes(1 << 20), "1.0 MiB");
    }
}

#[cfg(test)]
mod input_tests {
    use super::Browser;
    use gpui::{
        Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, ScrollDelta, ScrollEvent,
        TestAppContext, TouchPhase, point, px,
    };

    #[gpui::test]
    fn ctrl_wheel_resizes_file_items_without_scrolling(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        for i in 0..100 {
            std::fs::create_dir(tmp.path().join(format!("folder-{i:03}"))).unwrap();
        }
        let (app, cx) = cx.add_window_view(|w, cx| Browser::new(tmp.path().to_owned(), w, cx));
        cx.run_until_parked();

        for mode in [false, true] {
            assert_eq!(app.read_with(cx, |s, _| s.current().grid), mode);
            let before = cx.debug_bounds("row-0").unwrap();
            let wheel = |cx: &mut gpui::VisualTestContext, control, delta| {
                cx.simulate_event(ScrollEvent {
                    position: before.center(),
                    delta: ScrollDelta::Lines(point(0., delta)),
                    modifiers: Modifiers {
                        control,
                        ..Modifiers::none()
                    },
                    touch_phase: TouchPhase::Moved,
                    ..Default::default()
                });
                cx.run_until_parked();
            };
            let original_zoom = app.read_with(cx, |s, _| s.current().icon_zoom);
            wheel(cx, true, 1.);
            assert_eq!(
                app.read_with(cx, |s, _| s.current().icon_zoom),
                original_zoom + 1
            );
            wheel(cx, true, -1.);
            assert_eq!(
                app.read_with(cx, |s, _| s.current().icon_zoom),
                original_zoom
            );
            let offset =
                |s: &Browser, _: &gpui::App| s.current().scroll.0.borrow().base_handle.offset().y;
            assert_eq!(app.read_with(cx, offset), px(0.));
            wheel(cx, false, -1.);
            assert!(app.read_with(cx, offset) < px(0.));
            assert_eq!(
                app.read_with(cx, |s, _| s.current().icon_zoom),
                original_zoom
            );

            if !mode {
                let toggle = cx.debug_bounds("grid-toggle").unwrap().center();
                cx.simulate_click(toggle, Modifiers::none());
                cx.run_until_parked();
            }
        }
    }

    #[gpui::test]
    fn mouse_navigation(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_owned();
        std::fs::create_dir(root.join("src")).unwrap();
        let (app, cx) = cx.add_window_view(|w, cx| Browser::new(root.clone(), w, cx));
        cx.run_until_parked();
        let pos = cx.debug_bounds("row-0").expect("first entry").center();
        cx.simulate_click(pos, Modifiers::none());
        cx.run_until_parked();
        assert_eq!(app.read_with(cx, |s, _| s.current().selected), Some(0));
        cx.simulate_event(MouseDownEvent {
            position: pos,
            button: MouseButton::Left,
            modifiers: Modifiers::none(),
            click_count: 2,
            first_mouse: false,
        });
        cx.simulate_event(MouseUpEvent {
            position: pos,
            button: MouseButton::Left,
            modifiers: Modifiers::none(),
            click_count: 2,
        });
        cx.run_until_parked();
        assert_eq!(
            app.read_with(cx, |s, _| s.current().history.current().to_owned()),
            root.join("src")
        );
        // Pressing Up and releasing outside it must cancel navigation.
        let up = cx.debug_bounds("up").unwrap().center();
        cx.simulate_mouse_down(up, MouseButton::Left, Modifiers::none());
        cx.simulate_mouse_up(pos, MouseButton::Left, Modifiers::none());
        cx.run_until_parked();
        assert_eq!(
            app.read_with(cx, |s, _| s.current().history.current().to_owned()),
            root.join("src")
        );
        for (button, path) in [
            ("up", root.clone()),
            ("back", root.join("src")),
            ("forward", root.clone()),
        ] {
            let pos = cx.debug_bounds(button).unwrap().center();
            cx.simulate_click(pos, Modifiers::none());
            cx.run_until_parked();
            assert_eq!(
                app.read_with(cx, |s, _| s.current().history.current().to_owned()),
                path
            );
        }
    }
    #[gpui::test]
    fn controls_survive_theme_change(cx: &mut TestAppContext) {
        use super::Theme;
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_owned();
        std::fs::create_dir(root.join("src")).unwrap();
        std::fs::write(root.join("src/view.rs"), "").unwrap();
        std::fs::write(root.join("src/other.rs"), "").unwrap();
        let (app, cx) = cx.add_window_view(|w, cx| Browser::new(root.join("src"), w, cx));
        let click = |cx: &mut gpui::VisualTestContext, id: &'static str| {
            let pos = cx
                .debug_bounds(id)
                .unwrap_or_else(|| panic!("missing {id}"))
                .center();
            cx.simulate_click(pos, Modifiers::none());
            cx.run_until_parked();
        };
        assert_eq!(app.read_with(cx, |s, _| s.theme), Theme::Dark);
        click(cx, "theme");
        assert_eq!(app.read_with(cx, |s, _| s.theme), Theme::Light);
        click(cx, "hidden");
        assert!(app.read_with(cx, |s, _| s.current().hidden));
        click(cx, "filter");
        cx.simulate_keystrokes("v i e w");
        cx.run_until_parked();
        assert_eq!(app.read_with(cx, |s, _| s.current().visible.len()), 1);
        click(cx, "clear");
        assert!(app.read_with(cx, |s, _| s.current().query.is_empty()));
        click(cx, "crumb-1");
        assert_eq!(
            app.read_with(cx, |s, _| s.current().history.current().to_owned()),
            root
        );
        cx.simulate_keystrokes("ctrl-shift-l");
        assert_eq!(app.read_with(cx, |s, _| s.theme), Theme::Dark);
    }
}
