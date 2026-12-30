use super::*;
use crate::preview;
use hayro::hayro_syntax::Pdf;
use std::{path::Path, sync::mpsc::Sender, time::Duration};
mod document;
mod media;

#[derive(PartialEq, Clone, Copy)]
enum Kind {
    Photo,
    Pdf,
    Audio,
    Video,
    Text,
}
fn kind(path: &Path) -> Kind {
    if preview::picture(path) {
        return Kind::Photo;
    }
    match path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "pdf" => Kind::Pdf,
        "mp3" | "wav" | "flac" | "ogg" | "m4a" | "aac" | "aiff" | "opus" | "wma" => Kind::Audio,
        "mp4" | "mkv" | "webm" | "mov" | "avi" | "m4v" | "wmv" | "mpg" | "mpeg" | "ts" | "flv" => {
            Kind::Video
        }
        _ => Kind::Text,
    }
}

enum Loaded {
    Picture(Arc<RenderImage>, String, usize),
    Code(document::Code),
    Media(
        Sender<media::Action>,
        async_channel::Receiver<media::Update>,
    ),
}

pub(super) struct Look {
    path: PathBuf,
    kind: Kind,
    task: Option<Task<()>>,
    slideshow: Option<Task<()>>,
    image: Option<Arc<RenderImage>>,
    code: Option<document::Code>,
    player: Option<Sender<media::Action>>,
    state: media::State,
    pdf: Arc<std::sync::OnceLock<Pdf>>,
    page: usize,
    pages: usize,
    zoom: i32,
    rotation: u8,
    loading: bool,
    label: String,
    error: Option<String>,
}

fn load(
    path: PathBuf,
    kind: Kind,
    page: usize,
    rotation: u8,
    pdf: &std::sync::OnceLock<Pdf>,
) -> Result<Loaded, String> {
    if !preview::available(&path) {
        return Err("Select an available local file.".into());
    }
    match kind {
        Kind::Photo => match preview::full_picture(&path, rotation) {
            Some(preview::Content::Picture(pixels, w, h)) => {
                Ok(Loaded::Picture(pixels, format!("{w} × {h}"), 0))
            }
            _ => Err("Image is too large or cannot be decoded.".into()),
        },
        Kind::Pdf => {
            if pdf.get().is_none() {
                let _ = pdf.set(document::open_pdf(&path)?);
            }
            document::page(pdf.get().unwrap(), page).map(|(pixels, total)| {
                Loaded::Picture(pixels, format!("Page {} of {total}", page + 1), total)
            })
        }
        Kind::Text => document::code(&path).map(Loaded::Code),
        Kind::Audio | Kind::Video => media::start(path, kind == Kind::Video)
            .map(|(sender, updates)| Loaded::Media(sender, updates)),
    }
}

impl Workspace {
    pub(super) fn quick_open(&mut self, cx: &mut Context<Self>) {
        let tab = self.panes[self.active].read(cx).current();
        let Some(entry) = tab
            .selected
            .and_then(|i| tab.visible.get(i))
            .map(|i| &tab.listing.entries[*i])
        else {
            return;
        };
        if entry.folder {
            self.ops.status = "Select a file for Quick Look".into();
            cx.notify();
            return;
        }
        let path = entry.path.clone();
        self.quick_path(path, cx);
    }
    pub(super) fn quick_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let kind = kind(&path);
        let slideshow = self
            .ops
            .quick
            .as_mut()
            .and_then(|q| q.slideshow.take())
            .filter(|_| kind == Kind::Photo);
        self.quick_close(cx);
        self.ops.quick = Some(Look {
            path,
            kind,
            task: None,
            slideshow,
            image: None,
            code: None,
            player: None,
            state: Default::default(),
            pdf: Default::default(),
            page: 0,
            pages: 0,
            zoom: 100,
            rotation: 0,
            loading: true,
            label: String::new(),
            error: None,
        });
        self.quick_load(cx);
    }
    fn quick_close(&mut self, cx: &mut Context<Self>) {
        if let Some(mut q) = self.ops.quick.take() {
            q.replace_image(None, cx);
        }
        cx.notify();
    }
    fn quick_load(&mut self, cx: &mut Context<Self>) {
        let q = self.ops.quick.as_mut().unwrap();
        let (path, kind, page, rotation) = (q.path.clone(), q.kind, q.page, q.rotation);
        q.loading = true;
        q.error = None;
        let pdf = q.pdf.clone();
        let work = cx.background_spawn(async move {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                load(path, kind, page, rotation, &pdf)
            }))
            .unwrap_or_else(|_| Err("Could not render preview.".into()))
        });
        q.task = Some(cx.spawn(async move |this, cx| {
            let result = work.await;
            let Ok(Some(updates)) = this.update(cx, |s, cx| {
                let q = s.ops.quick.as_mut()?;
                q.loading = false;
                cx.notify();
                match result {
                    Ok(Loaded::Picture(image, label, total)) => {
                        q.replace_image(Some(image), cx);
                        q.label = label;
                        q.pages = total;
                    }
                    Ok(Loaded::Code(code)) => {
                        q.label = code.label.clone();
                        q.code = Some(code);
                    }
                    Ok(Loaded::Media(sender, updates)) => {
                        q.player = Some(sender);
                        q.loading = true;
                        return Some(updates);
                    }
                    Err(e) => q.error = Some(e),
                }
                None
            }) else {
                return;
            };
            while let Ok(update) = updates.recv().await {
                if this
                    .update(cx, |s, cx| {
                        let Some(q) = s.ops.quick.as_mut() else {
                            return;
                        };
                        q.loading = false;
                        match update {
                            Ok((state, frame)) => {
                                q.state = state;
                                if let Some(frame) = frame {
                                    q.replace_image(
                                        Some(Arc::new(RenderImage::new(vec![image::Frame::new(
                                            frame,
                                        )]))),
                                        cx,
                                    );
                                }
                            }
                            Err(e) => {
                                q.error = Some(e);
                                q.player = None;
                            }
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
        cx.notify();
    }
    fn quick_step(&mut self, forward: bool, slides: bool, cx: &mut Context<Self>) {
        let Some(q) = self.ops.quick.as_mut() else {
            return;
        };
        if !slides {
            q.slideshow = None;
        }
        let path = q.path.clone();
        if let Some(p) = &mut self.ops.gallery {
            if let Some(next) = p.step(forward, slides) {
                self.quick_path(next, cx);
            } else {
                q.slideshow = None;
                cx.notify();
            }
            return;
        }
        let changed = self.panes[self.active].update(cx, |b, cx| {
            let tab = b.current_mut();
            let count = tab.visible.len();
            let Some(current) = tab
                .visible
                .iter()
                .position(|i| tab.listing.entries[*i].path == path)
            else {
                return false;
            };
            for offset in 1..count {
                let i = (current + if forward { offset } else { count - offset }) % count;
                let entry = &tab.listing.entries[tab.visible[i]];
                if !entry.folder && (!slides || preview::picture(&entry.path)) {
                    tab.select(i, false, false);
                    tab.scroll
                        .scroll_to_item(i / tab.columns.max(1), ScrollStrategy::Nearest);
                    cx.notify();
                    return true;
                }
            }
            false
        });
        if changed {
            self.quick_open(cx);
        } else if slides {
            self.ops.quick.as_mut().unwrap().slideshow = None;
            cx.notify();
        }
    }
    fn quick_slides(&mut self, cx: &mut Context<Self>) {
        let q = self.ops.quick.as_mut().unwrap();
        if q.slideshow.take().is_none() {
            q.slideshow = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(3)).await;
                    if this
                        .update(cx, |s, cx| {
                            if s.ops
                                .quick
                                .as_ref()
                                .is_some_and(|q| !q.loading && q.slideshow.is_some())
                            {
                                s.quick_step(true, true, cx);
                            }
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            }));
        }
        cx.notify();
    }
    fn quick_control(&mut self, action: &str, cx: &mut Context<Self>) {
        let Some(q) = self.ops.quick.as_mut() else {
            return;
        };
        match action {
            "close" => self.quick_close(cx),
            "prev" | "next" => self.quick_step(action == "next", false, cx),
            "rotate" if q.kind == Kind::Photo && !q.loading => {
                q.rotation = (q.rotation + 1) % 4;
                self.quick_load(cx);
            }
            "slides" if q.kind == Kind::Photo => self.quick_slides(cx),
            "pageup" | "pagedown" if q.pages > 0 && !q.loading => {
                let page = if action == "pageup" {
                    q.page.saturating_sub(1)
                } else {
                    (q.page + 1).min(q.pages - 1)
                };
                if q.page != page {
                    q.page = page;
                    self.quick_load(cx);
                }
            }
            "in" | "out" | "fit" if matches!(q.kind, Kind::Photo | Kind::Pdf) => {
                q.zoom = match action {
                    "in" => (q.zoom + 25).min(400),
                    "out" => (q.zoom - 25).max(25),
                    _ => 100,
                }
            }
            _ => {
                if let Some(tx) = &q.player {
                    let _ = tx.send(match action {
                        "play" => media::Action::Toggle,
                        "back" => media::Action::Seek(-10.),
                        "forward" => media::Action::Seek(10.),
                        "louder" => media::Action::Volume(10),
                        "quieter" => media::Action::Volume(-10),
                        _ => return,
                    });
                }
            }
        }
        cx.notify();
    }
    pub(super) fn quick_key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) {
        cx.stop_propagation();
        let action = match e.keystroke.key.as_str() {
            "escape" | "space" if !e.is_held => "close",
            "left" => "prev",
            "right" => "next",
            "r" if !e.is_held => "rotate",
            "s" if !e.is_held => "slides",
            "pageup" | "up" => "pageup",
            "pagedown" | "down" => "pagedown",
            "=" | "+" | "plus" => "in",
            "-" | "minus" => "out",
            "0" => "fit",
            "k" if !e.is_held => "play",
            "j" => "back",
            "l" => "forward",
            _ => return,
        };
        self.quick_control(action, cx);
    }
}

fn time(s: f64) -> String {
    format!("{}:{:02}", s as u64 / 60, s as u64 % 60)
}

impl Look {
    fn replace_image(&mut self, image: Option<Arc<RenderImage>>, cx: &mut Context<Workspace>) {
        if let Some(old) = std::mem::replace(&mut self.image, image) {
            cx.drop_image(old, None);
        }
    }

    pub(super) fn card(&self, t: Palette, cx: &mut Context<Workspace>) -> Div {
        let control = |id: &'static str, label: &'static str| {
            button(id, label, t).on_click(cx.listener(move |s, _, _, cx| s.quick_control(id, cx)))
        };
        let name = self
            .path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let head = div()
            .flex()
            .items_center()
            .gap_2()
            .child(control("prev", "←"))
            .child(control("next", "→"))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(name),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(t.muted))
                    .child(self.label.clone()),
            )
            .child(control("close", "Close"));
        let mut body = div()
            .flex_1()
            .min_h_0()
            .rounded_md()
            .bg(rgb(0x10141c))
            .text_color(rgb(0xe1e7ee))
            .overflow_hidden()
            .flex()
            .items_center()
            .justify_center();
        if let Some(error) = &self.error {
            body = body.child(div().p_4().child(error.clone()));
        } else if self.loading {
            body = body.child("Loading preview…");
        } else if let Some(code) = &self.code {
            let font = if cfg!(windows) {
                "Consolas"
            } else if cfg!(target_os = "macos") {
                "Menlo"
            } else {
                "monospace"
            };
            let styled = StyledText::new(code.text.clone()).with_highlights(code.runs.iter().map(
                |(range, color)| {
                    (
                        range.clone(),
                        HighlightStyle {
                            color: Some(rgb(*color).into()),
                            ..Default::default()
                        },
                    )
                },
            ));
            body = body.child(
                div()
                    .id("quick-code")
                    .size_full()
                    .overflow_scroll()
                    .p_3()
                    .font_family(font)
                    .text_size(px(14.))
                    .line_height(px(20.))
                    .whitespace_nowrap()
                    .child(styled),
            );
        } else if let Some(frame) = &self.image {
            let scale = self.zoom as f32 / 100.;
            body = body.child(
                div()
                    .id(("quick-image", self.page))
                    .when(matches!(self.kind, Kind::Photo | Kind::Pdf), |el| {
                        el.on_scroll(cx.listener(|s, event: &ScrollEvent, _, cx| {
                            if event.modifiers.control || event.modifiers.platform {
                                let delta = event.delta.pixel_delta(px(32.)).y;
                                if delta != px(0.) {
                                    s.quick_control(if delta > px(0.) { "in" } else { "out" }, cx);
                                }
                                cx.stop_propagation();
                            }
                        }))
                    })
                    .size_full()
                    .overflow_scroll()
                    .flex()
                    .when(scale <= 1., |el| el.items_center().justify_center())
                    .child(
                        img(frame.clone())
                            .w(relative(scale))
                            .h(relative(scale))
                            .flex_shrink_0()
                            .object_fit(ObjectFit::Contain),
                    ),
            );
        } else if self.kind == Kind::Audio {
            body = body.child(
                div()
                    .text_size(px(88.))
                    .text_color(rgb(t.accent))
                    .child("♫"),
            );
        }
        let mut bar = div()
            .flex()
            .items_center()
            .justify_center()
            .gap_1()
            .flex_wrap()
            .text_sm();
        if matches!(self.kind, Kind::Photo | Kind::Pdf) {
            if self.kind == Kind::Pdf {
                bar = bar
                    .child(control("pageup", "Previous page"))
                    .child(control("pagedown", "Next page"));
            } else {
                bar = bar.child(control("rotate", "Rotate")).child(control(
                    "slides",
                    if self.slideshow.is_some() {
                        "Stop slideshow"
                    } else {
                        "Slideshow"
                    },
                ));
            }
            bar = bar
                .child(control("out", "−"))
                .child(format!("{}%", self.zoom))
                .child(control("in", "+"))
                .child(control("fit", "Fit"));
        } else if self.player.is_some() {
            let state = &self.state;
            bar = bar
                .child(control("back", "−10s"))
                .child(
                    control("play", if state.playing { "Pause" } else { "Play" }).bg(rgb(t.active)),
                )
                .child(control("forward", "+10s"))
                .child(format!(
                    "{} / {}",
                    time(state.position),
                    if state.duration > 0. {
                        time(state.duration)
                    } else {
                        "–:––".into()
                    }
                ))
                .child(control("quieter", "Vol −"))
                .child(format!("{}%", state.volume))
                .child(control("louder", "Vol +"));
        }
        let hint = if !self.state.note.is_empty() {
            self.state.note.as_str()
        } else {
            match self.kind {
                Kind::Audio | Kind::Video => "J / K / L   Seek back, play or pause, seek forward",
                Kind::Photo => "R   Rotate     S   Slideshow     + / −   Zoom",
                Kind::Pdf => "↑ ↓   Change page     + / −   Zoom",
                Kind::Text => "Scroll to read",
            }
        };
        let timeline = ScrollHandle::new();
        let card = div()
            .w(relative(0.92))
            .h(relative(0.92))
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .rounded_xl()
            .shadow_lg()
            .bg(rgb(t.canvas))
            .child(head)
            .child(body)
            .when(self.player.is_some() && self.state.duration > 0., |card| {
                let progress = (self.state.position / self.state.duration).clamp(0., 1.) as f32;
                card.child(
                    div()
                        .id("quick-timeline")
                        .debug_selector(|| "quick-timeline".into())
                        .track_scroll(&timeline)
                        .h(px(16.))
                        .flex()
                        .items_center()
                        .cursor_pointer()
                        .child(
                            div()
                                .w_full()
                                .h(px(5.))
                                .rounded_full()
                                .bg(rgb(t.line))
                                .child(
                                    div()
                                        .h_full()
                                        .w(relative(progress))
                                        .rounded_full()
                                        .bg(rgb(t.accent)),
                                ),
                        )
                        .on_click(cx.listener(move |s, e: &ClickEvent, _, _| {
                            let bounds = timeline.bounds();
                            if let Some(q) = &s.ops.quick
                                && let Some(tx) = &q.player
                                && bounds.size.width > px(0.)
                            {
                                let fraction = (f32::from(e.position().x - bounds.origin.x)
                                    / f32::from(bounds.size.width))
                                .clamp(0., 1.);
                                let _ = tx.send(media::Action::Seek(
                                    q.state.duration * fraction as f64 - q.state.position,
                                ));
                            }
                        })),
                )
            })
            .child(bar)
            .child(
                div()
                    .text_xs()
                    .text_center()
                    .text_color(rgb(t.muted))
                    .child(format!("← →   Files      {hint}      Space / Esc   Close")),
            );
        div()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x000000ad))
            .flex()
            .items_center()
            .justify_center()
            .child(card)
    }
}

#[cfg(test)]
mod tests {
    use super::{Workspace, document};
    use gpui::TestAppContext;
    use std::{fs, time::Duration};

    #[gpui::test]
    fn quick_look_selection_zoom_rotation_slides_and_close(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        for name in ["a.png", "c.png"] {
            image::RgbImage::new(32, 16)
                .save(tmp.path().join(name))
                .unwrap();
        }
        fs::write(tmp.path().join("b.rs"), "fn main() { let x = 42; }").unwrap();
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(tmp.path().into(), w, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("down space");
        cx.run_until_parked();
        ws.read_with(cx, |s, _| {
            assert!(s.ops.quick.as_ref().unwrap().image.is_some())
        });
        cx.simulate_keystrokes("r");
        cx.run_until_parked();
        cx.simulate_keystrokes("- s");
        cx.run_until_parked();
        ws.read_with(cx, |s, _| {
            let q = s.ops.quick.as_ref().unwrap();
            assert_eq!(q.zoom, 75);
            assert_eq!(q.rotation, 1);
            let size = q.image.as_ref().unwrap().size(0);
            assert!(size.height > size.width);
        });
        cx.dispatcher.advance_clock(Duration::from_secs(3));
        cx.run_until_parked();
        ws.read_with(cx, |s, _| {
            assert!(s.ops.quick.as_ref().unwrap().path.ends_with("c.png"))
        });
        cx.simulate_keystrokes("left");
        cx.run_until_parked();
        ws.read_with(cx, |s, _| {
            let q = s.ops.quick.as_ref().unwrap();
            assert!(q.slideshow.is_none());
            let code = q.code.as_ref().unwrap();
            assert_eq!(code.label, "Rust");
            assert!(code.runs.len() > 3);
        });
        cx.simulate_keystrokes("space");
        cx.run_until_parked();
        ws.read_with(cx, |s, cx| {
            assert!(s.ops.quick.is_none());
            assert_eq!(s.panes[0].read(cx).current().selected, Some(1));
        });
    }

    #[gpui::test]
    fn timeline_seeks_relative_to_current_position(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("test.txt"), "placeholder").unwrap();
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(tmp.path().into(), w, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("down space");
        cx.run_until_parked();
        // Drive the player controls with a test channel, without opening an audio device.
        let (tx, rx) = std::sync::mpsc::channel();
        ws.update(cx, |s, cx| {
            let q = s.ops.quick.as_mut().unwrap();
            q.code = None;
            q.kind = super::Kind::Audio;
            q.player = Some(tx);
            q.state.position = 20.;
            q.state.duration = 100.;
            cx.notify();
        });
        cx.run_until_parked();
        let point = cx.debug_bounds("quick-timeline").unwrap().center();
        cx.simulate_click(point, gpui::Modifiers::none());
        cx.run_until_parked();
        assert!(
            matches!(rx.try_recv(), Ok(super::media::Action::Seek(delta)) if (delta-30.).abs()<1.)
        );
        cx.simulate_keystrokes("k j l escape");
        assert!(matches!(rx.try_recv(), Ok(super::media::Action::Toggle)));
        assert!(matches!(
            rx.try_recv(),
            Ok(super::media::Action::Seek(-10.))
        ));
        assert!(matches!(rx.try_recv(), Ok(super::media::Action::Seek(10.))));
        assert!(matches!(
            rx.try_recv(),
            Err(std::sync::mpsc::TryRecvError::Disconnected)
        ));
    }

    #[test]
    fn code_truncation_and_binary() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("data.txt");
        fs::write(&path, b"a\0b").unwrap();
        assert!(document::code(&path).is_err());
        fs::write(&path, "字".repeat(25000)).unwrap();
        assert!(document::code(&path).unwrap().label.contains("truncated"));
    }

    #[gpui::test]
    fn quick_pdf_pages(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("sample.pdf");
        let mut pdf = "%PDF-1.4\n".to_string();
        let mut offsets = String::new();
        for (i, obj) in [
            "<< /Type /Catalog /Pages 2 0 R >>",
            "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 120 200] /Resources << >> >>",
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 120] /Resources << >> >>",
        ]
        .iter()
        .enumerate()
        {
            offsets.push_str(&format!("{:010} 00000 n \n", pdf.len()));
            pdf.push_str(&format!("{} 0 obj\n{obj}\nendobj\n", i + 1));
        }
        let offset = pdf.len();
        pdf.push_str(&format!("xref\n0 5\n0000000000 65535 f \n{offsets}trailer\n<< /Size 5 /Root 1 0 R >>\nstartxref\n{offset}\n%%EOF\n"));
        fs::write(&path, pdf).unwrap();
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(tmp.path().into(), w, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("down space");
        cx.run_until_parked();
        ws.read_with(cx, |s, _| {
            assert_eq!(s.ops.quick.as_ref().unwrap().pages, 2)
        });
        cx.simulate_keystrokes("down");
        cx.run_until_parked();
        ws.read_with(cx, |s, _| {
            let q = s.ops.quick.as_ref().unwrap();
            assert_eq!(q.page, 1);
            let size = q.image.as_ref().unwrap().size(0);
            assert!(size.width > size.height);
        });
        cx.simulate_keystrokes("escape");
    }
}
