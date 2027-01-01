use super::*;
use crate::gallery::lens;
mod detection;
mod visual;
use crate::{
    conversion::Kind,
    gallery::{self, Item},
};
use std::collections::BTreeSet;

#[derive(Default, PartialEq, Clone, Copy)]
enum Page {
    #[default]
    Gallery,
    Timeline,
    Similar,
    Lens,
    Detect,
    Map,
}
struct Editor {
    fields: [Prompt; 3],
    active: usize,
    saving: bool,
}
#[derive(Default)]
pub(super) struct Panel {
    page: Page,
    items: Vec<Item>,
    thumbs: Vec<Option<Arc<RenderImage>>>,
    world: Option<Arc<RenderImage>>,
    order: Vec<usize>,
    selected: BTreeSet<usize>,
    focus: Option<usize>,
    scroll: Option<UniformListScrollHandle>,
    job: Option<Arc<Control>>,
    status: String,
    editor: Option<Editor>,
    groups: usize,
    lens: visual::Search,
    scan: detection::Scan,
}
impl Drop for Panel {
    fn drop(&mut self) {
        if let Some(j) = &self.job {
            j.cancel();
        }
    }
}
fn picture(mut image: image::RgbaImage) -> Arc<RenderImage> {
    for p in image.pixels_mut() {
        p.0.swap(0, 2);
    }
    Arc::new(RenderImage::new(vec![image::Frame::new(image)]))
}
impl Panel {
    fn show(&mut self, page: Page) {
        if page == Page::Detect {
            self.show_detections();
            return;
        }
        if page == Page::Lens {
            if let Some(id) = self.focus {
                self.find_similar(id)
            } else {
                self.status = "Select a photo in Gallery first.".into()
            }
            return;
        }
        self.page = page;
        self.order = (0..self.items.len())
            .filter(|&i| match page {
                Page::Similar => self.items[i].group.is_some(),
                Page::Map => self.items[i].info.location.is_some(),
                _ => true,
            })
            .collect();
        match page {
            Page::Timeline => self
                .order
                .sort_by(|&i, &j| self.items[j].date.cmp(&self.items[i].date)),
            Page::Similar => self.order.sort_by_key(|&i| self.items[i].group),
            _ => (),
        }
        self.scroll = Some(UniformListScrollHandle::new());
        self.choose(self.order.first().copied());
    }
    fn choose(&mut self, id: Option<usize>) {
        self.focus = id;
        self.selected.clear();
        if let Some(id) = id {
            self.selected.insert(id);
        }
    }
    fn focus_at(&mut self, pos: usize) {
        if let Some(&id) = self.order.get(pos) {
            self.choose(Some(id));
            if let Some(scroll) = &self.scroll {
                scroll.scroll_to_item(pos / 4, ScrollStrategy::Nearest);
            }
        }
    }
    fn move_by(&mut self, delta: isize) {
        let pos = self
            .order
            .iter()
            .position(|i| Some(*i) == self.focus)
            .unwrap_or_default();
        self.focus_at(
            pos.saturating_add_signed(delta)
                .min(self.order.len().saturating_sub(1)),
        );
    }
    pub(super) fn step(&mut self, forward: bool, slides: bool) -> Option<PathBuf> {
        let pos = self.order.iter().position(|i| Some(*i) == self.focus)?;
        let n = self.order.len();
        for k in 1..n {
            let next = if forward {
                (pos + k) % n
            } else {
                (pos + n - k) % n
            };
            let id = self.order[next];
            if !slides || self.items[id].kind == Kind::Image {
                self.focus_at(next);
                return Some(self.items[id].path.clone());
            }
        }
        None
    }
    fn toggle(&mut self, id: usize) {
        if self.selected.remove(&id) {
            self.focus = self.selected.last().copied();
        } else {
            self.selected.insert(id);
            self.focus = Some(id);
        }
    }
    fn edit(&mut self) {
        let Some(item) = self.focus.and_then(|i| self.items.get(i)) else {
            return;
        };
        if !item.editable() {
            return;
        }
        let info = &item.info;
        self.editor = Some(Editor {
            fields: [
                field(info.artist.clone()),
                field(info.caption.clone()),
                field(info.captured.clone()),
            ],
            active: 0,
            saving: false,
        });
        self.status.clear();
    }
}

impl Workspace {
    pub(super) fn open_gallery(&mut self, cx: &mut Context<Self>) {
        self.scan_gallery(None, false, cx)
    }
    pub(super) fn open_lens(&mut self, cx: &mut Context<Self>) {
        let paths = self.panes[self.active].read(cx).current().selected_paths();
        let [path] = paths.as_slice() else { return };
        self.scan_gallery(Some(path.clone()), false, cx)
    }
    pub(super) fn open_detector(&mut self, cx: &mut Context<Self>) {
        let paths = self.panes[self.active].read(cx).current().selected_paths();
        let [path] = paths.as_slice() else { return };
        self.scan_gallery(Some(path.clone()), true, cx);
    }
    fn scan_gallery(&mut self, reference: Option<PathBuf>, detect: bool, cx: &mut Context<Self>) {
        self.ops.menu = None;
        let tab = self.panes[self.active].read(cx).current();
        if archive_source(tab.history.current(), cx).is_some() || tab.recursive {
            self.ops.status = "Open a local folder for Photo & Media Manager".into();
            cx.notify();
            return;
        }
        let mut paths: Vec<_> = tab
            .visible
            .iter()
            .map(|&i| &tab.listing.entries[i])
            .filter(|e| {
                !e.folder
                    && (!detect || reference.as_ref() == Some(&e.path))
                    && if reference.is_some() {
                        crate::conversion::kind(&e.path) == Some(Kind::Image)
                    } else {
                        gallery::supported(&e.path)
                    }
            })
            .take(gallery::LIMIT + 1)
            .map(|e| e.path.clone())
            .collect();
        if let Some(path) = &reference
            && !paths.iter().take(gallery::LIMIT).any(|p| p == path)
        {
            paths.insert(0, path.clone());
        }
        let total = paths.len().min(gallery::LIMIT);
        let token = Arc::new(Control::default());
        let mut p = Panel::default();
        p.job = Some(token.clone());
        p.status = format!("Reading {total} items…");
        self.ops.gallery = Some(p);
        cx.notify();
        let worker = token.clone();
        let (tx, rx) = async_channel::bounded(1);
        let task = cx.background_spawn(async move {
            let mut items = vec![];
            let mut index = lens::Index::default();
            let mut batch = vec![];
            let limited = paths.len() > gallery::LIMIT;
            for (i, path) in paths.into_iter().take(total).enumerate() {
                if worker.cancelled() {
                    return None;
                }
                if let Ok(Some((item, thumb))) = std::panic::catch_unwind(|| gallery::read(path)) {
                    index.0.push(thumb.as_ref().map(lens::Photo::new));
                    items.push(item.clone());
                    batch.push((item, thumb.map(picture)));
                }
                if i % 8 == 0 || i + 1 == total {
                    tx.send((i + 1, std::mem::take(&mut batch))).await.ok()?;
                }
            }
            index.train(&worker)?;
            let groups = gallery::group(&mut items);
            let map = items
                .iter()
                .any(|f| f.info.location.is_some())
                .then(|| picture(gallery::map()));
            Some((items, groups, map, limited, index))
        });
        cx.spawn(async move |this, cx| {
            while let Ok((count, batch)) = rx.recv().await {
                if this
                    .update(cx, |s, cx| {
                        if let Some(p) = &mut s.ops.gallery
                            && p.job.as_ref().is_some_and(|t| Arc::ptr_eq(t, &token))
                        {
                            for (item, thumb) in batch {
                                p.order.push(p.items.len());
                                p.items.push(item);
                                p.thumbs.push(thumb);
                            }
                            if p.scroll.is_none() {
                                p.show(Page::Gallery);
                            }
                            p.status = format!("Reading media · {count} of {total}");
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    return;
                }
            }
            let Some((items, groups, map, limited, index)) = task.await else {
                return;
            };
            let _ = this.update(cx, |s, cx| {
                if let Some(p) = &mut s.ops.gallery
                    && p.job.as_ref().is_some_and(|t| Arc::ptr_eq(t, &token))
                {
                    p.job = None;
                    p.status = format!(
                        "{} items · {} skipped{}",
                        items.len(),
                        total - items.len(),
                        if limited { " · First 1,000 only" } else { "" }
                    );
                    p.items = items;
                    p.groups = groups;
                    p.world = map;
                    p.lens.index = index;
                    if let Some(path) = reference {
                        if let Some(id) = p.items.iter().position(|i| i.path == path) {
                            if detect {
                                if p.items[id].dimensions.is_some() {
                                    p.choose(Some(id));
                                    s.detect_photos(false, cx);
                                    return;
                                }
                                p.status = "Image too large or unavailable for detection.".into();
                            } else {
                                p.find_similar(id);
                            }
                        } else {
                            p.status = "Could not read the reference photo.".into();
                        }
                    }
                    if p.focus.is_none() && p.page != Page::Lens {
                        p.show(Page::Gallery);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }
    fn close_gallery(&mut self, cx: &mut Context<Self>) {
        if let Some(mut p) = self.ops.gallery.take() {
            for image in p.thumbs.drain(..).flatten().chain(p.world.take()) {
                cx.drop_image(image, None);
            }
        }
        cx.notify();
    }
    fn gallery_preview(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = &self.ops.gallery
            && let Some(i) = p.focus
        {
            self.quick_path(p.items[i].path.clone(), cx);
        }
    }
    fn save_exif(&mut self, cx: &mut Context<Self>) {
        let Some(p) = &mut self.ops.gallery else {
            return;
        };
        let (Some(i), Some(editor)) = (p.focus, &mut p.editor) else {
            return;
        };
        if editor.saving {
            return;
        }
        editor.saving = true;
        p.status = "Saving a new JPEG…".into();
        cx.notify();
        let path = p.items[i].path.clone();
        let [artist, caption, taken] = editor.fields.each_ref().map(|f| f.text.clone());
        let task = cx.background_spawn(async move {
            std::panic::catch_unwind(|| gallery::edit_copy(&path, &artist, &caption, &taken))
                .unwrap_or_else(|_| Err(std::io::Error::other("Unreadable JPEG metadata")))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |s, cx| {
                let Some(p) = &mut s.ops.gallery else { return };
                match result {
                    Ok(dest) => {
                        p.editor = None;
                        p.status = format!(
                            "Saved {}",
                            dest.file_name().unwrap_or_default().to_string_lossy()
                        );
                        for pane in &s.panes {
                            pane.update(cx, |b, cx| b.refresh(cx));
                        }
                    }
                    Err(e) => {
                        if let Some(ed) = &mut p.editor {
                            ed.saving = false;
                        }
                        p.status = e.to_string();
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub(super) fn gallery_key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let Some(p) = &mut self.ops.gallery else {
            return;
        };
        let k = &e.keystroke;
        if let Some(ed) = &mut p.editor {
            if ed.saving {
                return;
            }
            match k.key.as_str() {
                "escape" => p.editor = None,
                "enter" if !e.is_held => self.save_exif(cx),
                "tab" => ed.active = (ed.active + if k.modifiers.shift { 2 } else { 1 }) % 3,
                _ => ed.fields[ed.active].edit(k, cx),
            }
        } else {
            match k.key.as_str() {
                "escape" => self.close_gallery(cx),
                "space" | "enter" if !e.is_held => self.gallery_preview(cx),
                "d" if !e.is_held && p.job.is_none() => self.detect_photos(false, cx),
                "l" if !e.is_held && p.job.is_none() => p.show(Page::Lens),
                "right" => p.move_by(1),
                "left" => p.move_by(-1),
                "up" => p.move_by(-4),
                "down" => p.move_by(4),
                "a" if k.modifiers.control || k.modifiers.platform => {
                    p.selected.extend(&p.order);
                    p.focus = p.focus.or_else(|| p.order.first().copied());
                }
                _ => (),
            }
        }
        cx.notify();
    }
}
fn row() -> Div {
    div().flex().items_center().gap_2()
}
fn hint(s: impl Into<SharedString>, t: Palette) -> Div {
    div().text_color(rgb(t.muted)).text_xs().child(s.into())
}
fn name(item: &Item) -> String {
    item.path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}
impl Panel {
    fn tiles(&self, t: Palette, cx: &mut Context<Workspace>) -> impl IntoElement {
        let rows = cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
            let Some(p) = &s.ops.gallery else {
                return vec![];
            };
            range
                .map(|r| {
                    row()
                        .h(px(142.))
                        .children(p.order.iter().skip(r * 4).take(4).map(|&id| {
                            let f = &p.items[id];
                            let caption = match p.page {
                                Page::Similar => {
                                    format!("Group {} · {}", f.group.unwrap_or(0), name(f))
                                }
                                Page::Detect => p.detection_caption(id),
                                Page::Lens => format!(
                                    "{}% · {}",
                                    p.lens.scores[id].unwrap_or_default(),
                                    name(f)
                                ),
                                Page::Timeline => f.date.clone(),
                                _ => name(f),
                            };
                            let thumb = div()
                                .flex()
                                .items_center()
                                .justify_center()
                                .h(px(96.))
                                .rounded_md()
                                .bg(rgb(t.rail))
                                .overflow_hidden();
                            let thumb = if let Some(pic) = &p.thumbs[id] {
                                thumb.child(
                                    img(pic.clone()).size_full().object_fit(ObjectFit::Contain),
                                )
                            } else {
                                thumb.child(match f.kind {
                                    Kind::Audio => "♫  Audio",
                                    Kind::Video => "▶  Video",
                                    _ => "Photo",
                                })
                            };
                            let marked = p.selected.contains(&id);
                            div()
                                .id(("photo", id))
                                .debug_selector(move || format!("photo-{id}"))
                                .cursor_pointer()
                                .p_1()
                                .w(relative(0.235))
                                .rounded_lg()
                                .bg(rgb(if marked { t.active } else { t.surface }))
                                .border_1()
                                .border_color(rgb(if p.focus == Some(id) {
                                    t.accent
                                } else {
                                    t.line
                                }))
                                .hover(move |b| b.bg(rgb(t.hover)))
                                .child(thumb)
                                .child(
                                    row()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(t.accent))
                                                .child(if marked { "✓" } else { " " }),
                                        )
                                        .child(div().min_w_0().truncate().text_xs().child(caption)),
                                )
                                .on_click(cx.listener(move |s, e: &ClickEvent, _, cx| {
                                    if let Some(p) = &mut s.ops.gallery {
                                        if e.modifiers().control || e.modifiers().platform {
                                            p.toggle(id);
                                        } else {
                                            p.choose(Some(id));
                                        }
                                        cx.notify();
                                    }
                                }))
                        }))
                })
                .collect::<Vec<_>>()
        });
        uniform_list(
            ("gallery-rows", self.page as usize),
            self.order.len().div_ceil(4),
            rows,
        )
        .track_scroll(self.scroll.as_ref().unwrap())
        .w_full()
        .h(px(if self.page == Page::Map { 144. } else { 426. }))
    }
    fn map(&self, t: Palette, cx: &mut Context<Workspace>) -> Div {
        let mut map = div()
            .relative()
            .w_full()
            .h(px(268.))
            .rounded_lg()
            .overflow_hidden();
        if let Some(pic) = &self.world {
            map = map.child(img(pic.clone()).size_full().object_fit(ObjectFit::Fill));
        }
        for (pos, &id) in self.order.iter().enumerate() {
            let Some((lat, lon)) = self.items[id].info.location else {
                continue;
            };
            let focus = self.focus == Some(id);
            map = map.child(
                div()
                    .id(("location", id))
                    .absolute()
                    .left(relative(((lon + 180.) / 360.) as f32))
                    .top(relative(((90. - lat) / 180.) as f32))
                    .ml(px(-5.))
                    .mt(px(-5.))
                    .size(px(if focus { 14. } else { 10. }))
                    .rounded_full()
                    .bg(rgb(if focus { 0xffb449 } else { 0x8affde }))
                    .border_1()
                    .border_color(rgb(t.rail))
                    .cursor_pointer()
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if let Some(p) = &mut s.ops.gallery {
                            p.focus_at(pos);
                            cx.notify();
                        }
                    })),
            );
        }
        map
    }
    fn details(&self, t: Palette, cx: &mut Context<Workspace>) -> Div {
        let mut side = div()
            .w(px(235.))
            .flex_shrink_0()
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .rounded_lg()
            .bg(rgb(t.surface))
            .text_sm();
        let Some(id) = self.focus else {
            return side.child("Select a file");
        };
        let f = &self.items[id];
        let d = &f.info;
        side = side
            .child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .truncate()
                    .child(name(f)),
            )
            .child(hint(
                format!(
                    "{} · {}",
                    view::bytes(f.bytes),
                    f.dimensions
                        .map(|(w, h)| format!("{w} × {h}"))
                        .unwrap_or_else(|| format!("{:?}", f.kind))
                ),
                t,
            ))
            .child(hint(
                if d.captured.is_empty() {
                    "Modified"
                } else {
                    "Captured"
                },
                t,
            ))
            .child(f.date.clone());
        for value in [&d.camera, &d.settings, &d.artist, &d.caption] {
            if !value.is_empty() {
                side = side.child(div().truncate().child(value.clone()));
            }
        }
        if let Some((lat, lon)) = d.location {
            side = side.child(hint(format!("GPS · {lat:.5}, {lon:.5}"), t));
        }
        side = side.child(
            button("photo-preview", "Quick Look · Space", t)
                .bg(rgb(t.active))
                .on_click(cx.listener(|s, _, _, cx| s.gallery_preview(cx))),
        );
        if self.page == Page::Detect {
            side = side.child(self.detection_detail(id, t));
            if self.job.is_none() {
                side = side.child(
                    button("detect-shelf", "Add selection to Shelf", t)
                        .on_click(cx.listener(|s, _, _, cx| s.collect_matches(cx))),
                );
            }
        }
        if self.page == Page::Lens {
            side = side
                .child(
                    button("lens-again", "Use as reference", t).on_click(cx.listener(
                        move |s, _, _, cx| {
                            if let Some(p) = &mut s.ops.gallery {
                                p.find_similar(id);
                                cx.notify()
                            }
                        },
                    )),
                )
                .child(
                    button("lens-shelf", "Add selection to Shelf", t)
                        .on_click(cx.listener(|s, _, _, cx| s.collect_matches(cx))),
                );
        }
        if self.job.is_none() && self.selected.len() == 1 && f.editable() {
            side = side.child(button("photo-edit", "Edit EXIF…", t).on_click(cx.listener(
                |s, _, _, cx| {
                    if let Some(p) = &mut s.ops.gallery {
                        p.edit();
                        cx.notify();
                    }
                },
            )));
        }
        if self
            .selected
            .iter()
            .all(|&idx| self.items[idx].kind == Kind::Image)
        {
            side = side.child(button("photo-optimize", "Optimize selection…", t).on_click(
                cx.listener(|s, _, _, cx| {
                    if let Some(p) = &s.ops.gallery {
                        let paths = p
                            .selected
                            .iter()
                            .map(|&id| p.items[id].path.clone())
                            .collect();
                        s.close_gallery(cx);
                        s.studio_files(paths, cx);
                    }
                }),
            ));
        }
        side.child(hint(
            format!(
                "{} selected · Ctrl/Cmd-click to toggle",
                self.selected.len()
            ),
            t,
        ))
    }
    pub(super) fn card(&self, t: Palette, cx: &mut Context<Workspace>) -> Div {
        let mut card = div()
            .flex()
            .flex_col()
            .p_4()
            .gap_2()
            .bg(rgb(t.canvas))
            .rounded_xl()
            .shadow_lg()
            .text_color(rgb(t.text));
        if let Some(ed) = &self.editor {
            card = card
                .child(div().text_lg().child("Edit JPEG metadata"))
                .child(hint(
                    "Save an edited copy beside the original. Tab switches fields.",
                    t,
                ));
            for (i, label) in ["Artist", "Description", "Date taken · YYYY-MM-DD HH:MM:SS"]
                .into_iter()
                .enumerate()
            {
                card = card.child(
                    div()
                        .id(("exif-field", i))
                        .cursor_pointer()
                        .child(hint(label, t))
                        .child(if ed.active == i {
                            ed.fields[i].input(t)
                        } else {
                            div()
                                .bg(rgb(t.surface))
                                .h(px(40.))
                                .p_2()
                                .truncate()
                                .child(ed.fields[i].text.clone())
                        })
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if let Some(ed) = s.ops.gallery.as_mut().and_then(|p| p.editor.as_mut())
                                && !ed.saving
                            {
                                ed.active = i;
                                cx.notify();
                            }
                        })),
                );
            }
            if !ed.saving {
                card = card.child(
                    row()
                        .child(
                            button("exif-save", "Save copy", t)
                                .bg(rgb(t.active))
                                .on_click(cx.listener(|s, _, _, cx| s.save_exif(cx))),
                        )
                        .child(button("exif-cancel", "Cancel", t).on_click(cx.listener(
                            |s, _, _, cx| {
                                if let Some(p) = &mut s.ops.gallery {
                                    p.editor = None;
                                    cx.notify();
                                }
                            },
                        ))),
                );
            }
        } else {
            card = card.child(
                row()
                    .child(
                        div()
                            .flex_1()
                            .text_lg()
                            .font_weight(FontWeight::BOLD)
                            .child("Photo & Media Manager"),
                    )
                    .child(
                        button(
                            "gallery-close",
                            if self.job.is_some() {
                                "Cancel"
                            } else {
                                "Close"
                            },
                            t,
                        )
                        .on_click(cx.listener(|s, _, _, cx| s.close_gallery(cx))),
                    ),
            );
            if self.job.is_none() {
                card = card.child(
                    row()
                        .flex_wrap()
                        .text_sm()
                        .children(
                            [
                                ("photos", "Gallery", Page::Gallery),
                                ("timeline", "Timeline", Page::Timeline),
                                ("similar", "Similar", Page::Similar),
                                ("lens", "Lens · L", Page::Lens),
                                ("detect", "Objects & faces", Page::Detect),
                                ("map", "Map", Page::Map),
                            ]
                            .map(|(id, label, page)| {
                                button(id, label, t)
                                    .when(page == self.page, |b| b.bg(rgb(t.active)))
                                    .on_click(cx.listener(move |s, _, _, cx| {
                                        if let Some(p) = &mut s.ops.gallery {
                                            if page != Page::Lens || p.page != Page::Lens {
                                                p.show(page);
                                            }
                                            cx.notify();
                                        }
                                    }))
                            }),
                        )
                        .child(hint(
                            match self.page {
                                Page::Gallery => "Arrow keys to browse".into(),
                                Page::Lens => format!("{} ranked photos", self.order.len()),
                                Page::Detect => "D to scan · No identification".into(),
                                Page::Map => {
                                    format!("{} geotagged · Natural Earth", self.order.len())
                                }
                                Page::Timeline => "Newest first · EXIF or file date".into(),
                                Page::Similar => format!("{} possible groups", self.groups),
                            },
                            t,
                        )),
                );
            }
            if self.page == Page::Detect {
                card = card.child(self.detection_bar(t, cx));
            }
            if self.page == Page::Lens {
                card = card.child(self.lens_bar(t, cx));
            }
            if self.job.is_none() || !self.order.is_empty() {
                if self.order.is_empty() {
                    card = card.child(div().p_4().child(match self.page {
                        Page::Detect => "No readable photos in this view.",
                        Page::Similar => "No visually similar photos found.",
                        Page::Lens if self.lens.close_only => {
                            "No close matches. Choose All to see more photos."
                        }
                        Page::Lens => "No other readable photos in this view.",
                        Page::Map => "No photos with EXIF GPS coordinates.",
                        _ => "No supported media in the current view.",
                    }));
                } else {
                    let mut grid = div().flex_1().min_w_0();
                    if self.page == Page::Map {
                        grid = grid.child(self.map(t, cx));
                    }
                    card = card.child(
                        div()
                            .flex()
                            .gap_2()
                            .child(grid.child(self.tiles(t, cx)))
                            .child(self.details(t, cx)),
                    );
                }
            }
        }
        card = card.child(hint(self.status.clone(), t));
        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x00000088))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .id("gallery-scroll")
                    .w(px(860.))
                    .max_w(relative(0.96))
                    .max_h(relative(0.95))
                    .overflow_y_scroll()
                    .child(card),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{Page, Workspace};
    use gpui::{Modifiers, TestAppContext};
    #[gpui::test]
    fn media_gallery_browsing_and_batch(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        for n in ["one.jpg", "two.jpg"] {
            image::RgbImage::new(80, 60)
                .save(tmp.path().join(n))
                .unwrap();
        }
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(tmp.path().into(), w, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("f3");
        cx.run_until_parked();
        ws.read_with(cx, |s, _| {
            let p = s.ops.gallery.as_ref().unwrap();
            assert_eq!(p.items.len(), 2);
            assert_eq!(p.groups, 1);
        });
        for id in ["timeline", "map", "similar", "photo-edit", "exif-cancel"] {
            let pos = cx.debug_bounds(id).unwrap().center();
            cx.simulate_click(pos, Modifiers::none());
            cx.run_until_parked();
        }
        cx.simulate_keystrokes("space");
        cx.run_until_parked();
        ws.read_with(cx, |s, _| assert!(s.ops.quick.is_some()));
        cx.simulate_keystrokes("right escape ctrl-a");
        cx.run_until_parked();
        ws.read_with(cx, |s, _| {
            let p = s.ops.gallery.as_ref().unwrap();
            assert!(p.page == Page::Similar);
            assert_eq!(p.focus, Some(1));
            assert_eq!(p.selected.len(), 2);
        });
        let pos = cx.debug_bounds("photo-optimize").unwrap().center();
        cx.simulate_click(pos, Modifiers::none());
        cx.run_until_parked();
        ws.read_with(cx, |s, _| {
            assert!(s.ops.gallery.is_none());
            assert!(s.ops.studio.is_some());
        });
    }
}
