use super::*;
use crate::conversion::{self, Format, Job, Kind, Options, Plan, Report};
use Format::*;

enum Outcome {
    Preview(conversion::Preview),
    Finished(Report),
}
struct Sample {
    image: Arc<RenderImage>,
    caption: String,
}
impl Sample {
    fn new(pixels: image::RgbaImage, (w, h, n): (u32, u32, u64)) -> Self {
        Self {
            image: Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])),
            caption: format!("{w} × {h}  ·  {}", crate::view::bytes(n)),
        }
    }
}

pub(super) struct Panel {
    plan: Plan,
    kind: Kind,
    job: Option<Arc<Job>>,
    samples: Option<[Sample; 2]>,
    report: Option<Report>,
    cancelling: bool,
}
impl Drop for Panel {
    fn drop(&mut self) {
        if let Some(j) = &self.job {
            j.cancel();
        }
    }
}
impl Workspace {
    pub(super) fn open_studio(&mut self, cx: &mut Context<Self>) {
        self.ops.menu = None;
        let files = self.panes[self.active].read(cx).current().selected_paths();
        if files.is_empty() {
            let picker = cx.prompt_for_paths(PathPromptOptions {
                files: true,
                directories: false,
                multiple: true,
                prompt: Some("Choose files".into()),
            });
            cx.spawn(async move |this, cx| {
                if let Ok(Ok(Some(files))) = picker.await {
                    let _ = this.update(cx, |s, cx| s.studio_files(files, cx));
                }
            })
            .detach();
        } else {
            self.studio_files(files, cx);
        }
    }
    pub(super) fn studio_files(&mut self, files: Vec<PathBuf>, cx: &mut Context<Self>) {
        let Some(first) = files.first() else { return };
        let kind = conversion::kind(first);
        if let Some(kind) = kind
            && files
                .iter()
                .all(|p| conversion::kind(p) == Some(kind) && archive_source(p, cx).is_none())
        {
            let format = if kind == Kind::Pdf && files.len() > 1 {
                Merge
            } else {
                conversion::formats(kind)[0]
            };
            self.ops.studio = Some(Panel {
                plan: Plan {
                    files,
                    destination: None,
                    options: Options::new(format),
                },
                kind,
                job: None,
                samples: None,
                report: None,
                cancelling: false,
            });
        } else {
            self.ops.failed = true;
            self.ops.status =
                "Select local files of one type · images, videos, audio or PDFs.".into();
        }
        cx.notify();
    }
    pub(super) fn studio_key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) {
        cx.stop_propagation();
        if e.is_held {
            return;
        }
        match e.keystroke.key.as_str() {
            "escape" => self.close_studio(cx),
            "enter" => self.start_conversion(false, cx),
            _ => (),
        }
    }
    fn close_studio(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = &mut self.ops.studio {
            if let Some(j) = &p.job {
                j.cancel();
                p.cancelling = true;
            } else {
                p.clear(cx);
                self.ops.studio = None;
            }
            cx.notify();
        }
    }
    fn studio_folder(&mut self, cx: &mut Context<Self>) {
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Save converted files here".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picker.await {
                let _ = this.update(cx, |s, cx| {
                    if let Some(p) = &mut s.ops.studio
                        && p.job.is_none()
                    {
                        p.plan.destination = paths.into_iter().next();
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }
    fn start_conversion(&mut self, preview: bool, cx: &mut Context<Self>) {
        let Some(p) = &mut self.ops.studio else {
            return;
        };
        if p.job.is_some() || p.report.is_some() {
            return;
        }
        p.clear(cx);
        let job = Arc::new(Job::default());
        p.job = Some(job.clone());
        p.cancelling = false;
        let plan = p.plan.clone();
        let worker = job.clone();
        let work = cx.background_spawn(async move {
            if preview {
                plan.preview(&worker)
                    .map(Outcome::Preview)
                    .unwrap_or_else(|e| {
                        Outcome::Finished(Report {
                            cancelled: false,
                            errors: vec![e.to_string()],
                            saved: vec![],
                        })
                    })
            } else {
                Outcome::Finished(plan.run(&worker))
            }
        });
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(200))
                    .await;
                if this
                    .update(cx, |s, cx| {
                        let active = s
                            .ops
                            .studio
                            .as_ref()
                            .and_then(|p| p.job.as_ref())
                            .is_some_and(|j| Arc::ptr_eq(j, &job));
                        if active {
                            cx.notify();
                        }
                        active
                    })
                    .ok()
                    != Some(true)
                {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |s, cx| {
                let Some(p) = &mut s.ops.studio else { return };
                p.job = None;
                match result {
                    Outcome::Preview(v) if !p.cancelling => {
                        p.samples = Some([
                            Sample::new(v.before, v.input),
                            Sample::new(v.after, v.output),
                        ])
                    }
                    Outcome::Finished(r) if !preview || !p.cancelling => {
                        let refresh = !r.saved.is_empty();
                        p.report = Some(r);
                        if refresh {
                            for pane in &s.panes {
                                pane.update(cx, |b, cx| b.refresh(cx));
                            }
                        }
                    }
                    _ => (),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

impl Panel {
    fn clear(&mut self, cx: &mut Context<Workspace>) {
        if let Some(images) = self.samples.take() {
            for sample in images {
                cx.drop_image(sample.image, None);
            }
        }
    }
    fn choices(
        &self,
        title: &'static str,
        items: impl IntoIterator<Item = (&'static str, Options, bool)>,
        t: Palette,
        cx: &mut Context<Workspace>,
    ) -> Div {
        let mut row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .child(div().w(px(110.)).text_color(rgb(t.muted)).child(title));
        for (label, next, selected) in items {
            row = row.child(
                button(label, label, t)
                    .px_2()
                    .bg(rgb(if selected { t.active } else { t.surface }))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if let Some(p) = &mut s.ops.studio {
                            p.clear(cx);
                            p.plan.options = next;
                            cx.notify();
                        }
                    })),
            );
        }
        row
    }
    pub(super) fn card(&self, t: Palette, cx: &mut Context<Workspace>) -> Div {
        let o = self.plan.options;
        let fmt = o.format;
        let files = &self.plan.files;
        let note = |text: String| div().text_xs().text_color(rgb(t.muted)).child(text);
        let mut card = div()
            .flex()
            .flex_col()
            .gap_3()
            .p_5()
            .w(px(620.))
            .rounded_xl()
            .bg(rgb(t.canvas))
            .text_color(rgb(t.text))
            .text_sm()
            .child(div().text_lg().child("File Conversion Studio"))
            .child(
                note(format!(
                    "{} selected   ·   {}{}",
                    files.len(),
                    files[0].file_name().unwrap_or_default().to_string_lossy(),
                    if files.len() > 1 { " …" } else { "" }
                ))
                .truncate(),
            );
        let mut actions = div().flex().justify_end().gap_2();
        if let Some(job) = &self.job {
            let (progress, status) = job.status();
            card = card
                .child(if self.cancelling {
                    "Cancelling…".to_owned()
                } else if status.is_empty() {
                    "Preparing…".to_owned()
                } else {
                    status
                })
                .child(
                    div()
                        .bg(rgb(t.surface))
                        .h(px(5.))
                        .child(div().bg(rgb(t.accent)).h_full().w(relative(progress))),
                );
        } else if let Some(r) = &self.report {
            card = card.child(format!(
                "{}{} saved   ·   {} skipped",
                if r.cancelled { "Cancelled   ·   " } else { "" },
                r.saved.len(),
                r.errors.len()
            ));
            let mut list = div()
                .id("conversion-log")
                .max_h(px(270.))
                .overflow_y_scroll();
            for e in &r.errors {
                list = list.child(div().text_color(rgb(t.error)).child(e.clone()));
            }
            for path in &r.saved {
                list = list.child(note(path.display().to_string()));
            }
            card = card.child(list);
            actions = actions.child(button("studio-back", "Back", t).on_click(cx.listener(
                |s, _, _, cx| {
                    if let Some(p) = &mut s.ops.studio {
                        p.report = None;
                        cx.notify();
                    }
                },
            )));
        } else {
            card = card.child(
                self.choices(
                    "Convert to",
                    conversion::formats(self.kind)
                        .iter()
                        .copied()
                        .filter(|f| *f != Merge || files.len() > 1)
                        .map(|f| (f.label(), Options::new(f), fmt == f)),
                    t,
                    cx,
                ),
            );
            if self.kind == Kind::Image {
                let web = Options {
                    max_edge: 1920,
                    ..Options::new(Webp)
                };
                let mail = Options {
                    max_edge: 1080,
                    quality: 70,
                    ..Options::new(Jpg)
                };
                card = card
                    .child(self.choices(
                        "Presets",
                        [("Web", web, o == web), ("Email", mail, o == mail)],
                        t,
                        cx,
                    ))
                    .child(
                        self.choices(
                            "Longest edge",
                            [
                                ("Original", 0),
                                ("640", 640),
                                ("1080", 1080),
                                ("1920", 1920),
                                ("3840", 3840),
                            ]
                            .map(|(l, v)| (l, Options { max_edge: v, ..o }, o.max_edge == v)),
                            t,
                            cx,
                        ),
                    )
                    .child(
                        self.choices(
                            "Center crop",
                            [
                                ("None", None),
                                ("1:1", Some((1, 1))),
                                ("16:9", Some((16, 9))),
                                ("4:5", Some((4, 5))),
                            ]
                            .map(|(l, v)| (l, Options { crop: v, ..o }, o.crop == v)),
                            t,
                            cx,
                        ),
                    );
                if fmt.quality() {
                    card = card.child(
                        self.choices(
                            "Quality",
                            [
                                ("60%", 60),
                                ("70%", 70),
                                ("80%", 80),
                                ("90%", 90),
                                ("100%", 100),
                            ]
                            .map(|(l, v)| (l, Options { quality: v, ..o }, o.quality == v)),
                            t,
                            cx,
                        ),
                    );
                }
                if let Some(samples) = &self.samples {
                    let mut row = div().flex().gap_2();
                    for (label, sample) in [
                        "Before",
                        if fmt == Avif {
                            "After (estimate)"
                        } else {
                            "After"
                        },
                    ]
                    .into_iter()
                    .zip(samples)
                    {
                        row = row.child(
                            div()
                                .flex_1()
                                .child(
                                    div().h(px(142.)).bg(rgb(t.surface)).child(
                                        img(sample.image.clone())
                                            .size_full()
                                            .object_fit(ObjectFit::Contain),
                                    ),
                                )
                                .child(note(format!("{label}   ·   {}", sample.caption))),
                        );
                    }
                    card = card.child(row);
                }
                actions = actions.child(
                    button("preview-first", "Preview first file", t)
                        .bg(rgb(t.surface))
                        .on_click(cx.listener(|s, _, _, cx| s.start_conversion(true, cx))),
                );
            }
            if fmt.video() || fmt == Gif {
                let widths = if fmt == Gif {
                    [("320", 320), ("480", 480), ("640", 640), ("800", 800)]
                } else {
                    [
                        ("Original", 0),
                        ("720", 720),
                        ("1280", 1280),
                        ("1920", 1920),
                    ]
                };
                card = card.child(self.choices(
                    "Max width",
                    widths.map(|(l, v)| (l, Options { max_edge: v, ..o }, o.max_edge == v)),
                    t,
                    cx,
                ));
                if fmt.video() {
                    card = card.child(
                        self.choices(
                            "Approx. size",
                            [
                                ("Auto", 0),
                                ("10 MiB", 10),
                                ("25 MiB", 25),
                                ("50 MiB", 50),
                                ("100 MiB", 100),
                            ]
                            .map(|(l, v)| (l, Options { target_mib: v, ..o }, o.target_mib == v)),
                            t,
                            cx,
                        ),
                    );
                }
            }
            if fmt.audio() && self.kind == Kind::Video {
                card = card.child(note(
                    "Extract the first audio track from each video.".into(),
                ));
            }
            if matches!(fmt, Aac | Mp3) {
                card = card.child(
                    self.choices(
                        "Audio kbps",
                        [
                            ("96", 96),
                            ("128", 128),
                            ("192", 192),
                            ("256", 256),
                            ("320", 320),
                        ]
                        .map(|(l, v)| (l, Options { kbps: v, ..o }, o.kbps == v)),
                        t,
                        cx,
                    ),
                );
            }
            if !cfg!(bundled_media) && matches!(fmt, Webm | Mp3) {
                card = card.child(note(
                    "Use FilePika Media for built-in codecs or install FFmpeg and FFprobe with MP3 and VP9 + Opus support.".into(),
                ));
            }
            if fmt == Merge {
                let mut list = div().id("pdf-order").max_h(px(180.)).overflow_y_scroll();
                for (i, path) in files.iter().enumerate() {
                    let mut row = div().flex().items_center().gap_2().child(
                        div()
                            .flex_1()
                            .truncate()
                            .child(format!("{}. {}", i + 1, path.display())),
                    );
                    if i > 0 {
                        row = row.child(
                            div()
                                .id(("move-up", i))
                                .cursor_pointer()
                                .text_color(rgb(t.accent))
                                .child("Move up")
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    if let Some(p) = &mut s.ops.studio {
                                        p.plan.files.swap(i - 1, i);
                                        cx.notify();
                                    }
                                })),
                        );
                    }
                    list = list.child(row);
                }
                card = card.child(list);
            }
            if self.kind == Kind::Pdf {
                card = card.child(note(
                    "Use unlocked PDFs. Signatures, forms and bookmarks may not carry over.".into(),
                ));
            }
            if self.kind == Kind::Image {
                card = card.child(note("Single frame only. Metadata is removed.".into()));
            }
            let mut dest = div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div().flex_1().truncate().child(
                        self.plan
                            .destination
                            .as_ref()
                            .map(|p| p.display().to_string())
                            .unwrap_or_else(|| "Save beside originals".into()),
                    ),
                )
                .child(
                    button("studio-folder", "Choose folder…", t)
                        .bg(rgb(t.surface))
                        .on_click(cx.listener(|s, _, _, cx| s.studio_folder(cx))),
                );
            if self.plan.destination.is_some() {
                dest = dest.child(button("studio-default", "Reset", t).on_click(cx.listener(
                    |s, _, _, cx| {
                        if let Some(p) = &mut s.ops.studio {
                            p.plan.destination = None;
                            cx.notify();
                        }
                    },
                )));
            }
            card = card.child(dest).child(note(
                "Originals stay intact. Duplicate names get a number.".into(),
            ));
            actions = actions.child(
                button("studio-go", "Convert", t)
                    .bg(rgb(t.active))
                    .on_click(cx.listener(|s, _, _, cx| s.start_conversion(false, cx))),
            );
        }
        actions = actions.child(
            button(
                "studio-close",
                if self.job.is_some() {
                    "Cancel"
                } else {
                    "Close"
                },
                t,
            )
            .on_click(cx.listener(|s, _, _, cx| s.close_studio(cx))),
        );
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
                    .id("studio-scroll")
                    .max_h(relative(0.95))
                    .overflow_y_scroll()
                    .child(card.child(actions)),
            )
    }
}
#[cfg(test)]
mod tests {
    use super::Workspace;
    use gpui::TestAppContext;
    #[gpui::test]
    fn conversion_studio_shortcut(cx: &mut TestAppContext) {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("test.png");
        image::RgbImage::new(10, 10).save(&path).unwrap();
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(d.path().into(), w, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("down ctrl-shift-m");
        cx.run_until_parked();
        ws.read_with(cx, |s, _| {
            assert_eq!(s.ops.studio.as_ref().unwrap().plan.files, vec![path])
        });
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        assert!(d.path().join("test.webp").is_file());
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        ws.read_with(cx, |s, _| assert!(s.ops.studio.is_none()));
    }
}
