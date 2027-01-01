use super::*;
use crate::gallery::detect::{self, Detectors, Hit};
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Scan {
    hits: BTreeMap<usize, Vec<Hit>>,
    filter: Option<&'static str>,
    notices: bool,
}
impl Panel {
    pub(super) fn show_detections(&mut self) {
        self.page = Page::Detect;
        self.scan.filter = None;
        self.order = self
            .items
            .iter()
            .enumerate()
            .filter_map(|(i, f)| f.dimensions.map(|_| i))
            .collect();
        self.scroll = Some(UniformListScrollHandle::new());
        self.selected
            .retain(|i| self.items[*i].dimensions.is_some());
        if self.selected.is_empty() {
            self.choose(self.order.first().copied())
        } else if !self.focus.is_some_and(|id| self.selected.contains(&id)) {
            self.focus = self.selected.first().copied();
        }
        if let Some(id) = self.focus
            && let Some(pos) = self.order.iter().position(|&i| i == id)
        {
            self.scroll
                .as_ref()
                .unwrap()
                .scroll_to_item(pos / 4, ScrollStrategy::Nearest);
        }
    }
    fn apply_filter(&mut self, label: Option<&'static str>) {
        self.show_detections();
        self.scan.filter = label;
        if let Some(label) = label {
            self.order.retain(|i| {
                self.scan
                    .hits
                    .get(i)
                    .is_some_and(|hits| hits.iter().any(|h| h.label == label))
            });
            self.scroll = Some(UniformListScrollHandle::new());
            self.choose(self.order.first().copied());
        }
    }
    pub(super) fn detection_caption(&self, id: usize) -> String {
        let Some(hits) = self.scan.hits.get(&id) else {
            return name(&self.items[id]);
        };
        let faces = hits.iter().filter(|h| h.label == "face").count();
        format!("{faces} faces · {} objects", hits.len() - faces)
    }
    pub(super) fn detection_bar(&self, t: Palette, cx: &mut Context<Workspace>) -> Div {
        let mut bar = div().flex().flex_col().gap_1();
        if self.job.is_some() {
            return bar.child(row().child(hint("Analyzing locally…", t)).child(
                button("detect-stop", "Stop scan", t).on_click(cx.listener(|s, _, _, _| {
                    if let Some(job) = s.ops.gallery.as_ref().and_then(|p| p.job.as_ref()) {
                        job.cancel()
                    }
                })),
            ));
        }
        bar = bar.child(
            row()
                .flex_wrap()
                .child(
                    button("detect-selected", "Scan selection", t)
                        .bg(rgb(t.active))
                        .on_click(cx.listener(|s, _, _, cx| s.detect_photos(false, cx))),
                )
                .child(
                    button("detect-all", "Scan gallery", t)
                        .on_click(cx.listener(|s, _, _, cx| s.detect_photos(true, cx))),
                )
                .child(
                    button("detect-credits", "Model licenses", t).on_click(cx.listener(
                        |s, _, _, cx| {
                            if let Some(p) = &mut s.ops.gallery {
                                p.scan.notices = !p.scan.notices;
                                cx.notify()
                            }
                        },
                    )),
                )
                .child(hint(
                    format!("{} scanned · Offline", self.scan.hits.len()),
                    t,
                )),
        );
        if self.scan.notices {
            return bar.child(
                div()
                    .id("lens-notices")
                    .max_h(px(160.))
                    .overflow_y_scroll()
                    .text_xs()
                    .child(detect::NOTICES),
            );
        }
        let labels: BTreeSet<_> = self.scan.hits.values().flatten().map(|h| h.label).collect();
        if !labels.is_empty() {
            bar = bar.child(
                div()
                    .id("detected-labels")
                    .max_h(px(84.))
                    .overflow_y_scroll()
                    .child(
                        row().flex_wrap().children(
                            std::iter::once(None)
                                .chain(labels.into_iter().map(Some))
                                .enumerate()
                                .map(|(i, label)| {
                                    button("detect-label", label.unwrap_or("All photos"), t)
                                        .id(("detected", i))
                                        .debug_selector(move || {
                                            format!("detect-{}", label.unwrap_or("reset"))
                                        })
                                        .when(self.scan.filter == label, |b| b.bg(rgb(t.active)))
                                        .on_click(cx.listener(move |s, _, _, cx| {
                                            if let Some(p) = &mut s.ops.gallery {
                                                p.apply_filter(label);
                                                cx.notify()
                                            }
                                        }))
                                }),
                        ),
                    ),
            );
        }
        bar
    }
    pub(super) fn detection_detail(&self, id: usize, t: Palette) -> Div {
        let mut panel = div().flex().flex_col().gap_1();
        let Some(hits) = self.scan.hits.get(&id) else {
            return panel.child(hint("Scan to find objects and faces.", t));
        };
        if hits.is_empty() {
            return panel.child(hint("No confident detections.", t));
        }
        if let (Some(pic), Some((w, h))) = (&self.thumbs[id], self.items[id].dimensions) {
            let scale = (207. / w as f32).min(175. / h as f32);
            let (width, height) = (w as f32 * scale, h as f32 * scale);
            panel = panel.child(
                div()
                    .relative()
                    .w(px(width))
                    .h(px(height))
                    .flex_shrink_0()
                    .child(img(pic.clone()).size_full().object_fit(ObjectFit::Fill))
                    .children(hits.iter().map(|hit| {
                        let [x, y, w, h] = hit.rect;
                        div()
                            .absolute()
                            .left(relative(x))
                            .top(relative(y))
                            .w(relative(w))
                            .h(relative(h))
                            .border_2()
                            .border_color(rgb(if hit.label == "face" { t.mint } else { t.blue }))
                    })),
            );
        }
        panel.child(
            div()
                .id("hit-list")
                .max_h(px(96.))
                .overflow_y_scroll()
                .children(hits.iter().map(|hit| {
                    row()
                        .justify_between()
                        .text_xs()
                        .child(
                            div()
                                .text_color(rgb(if hit.label == "face" { t.mint } else { t.blue }))
                                .child(hit.label),
                        )
                        .child(format!("{:.0}%", hit.score * 100.))
                })),
        )
    }
}
impl Workspace {
    pub(super) fn detect_photos(&mut self, all: bool, cx: &mut Context<Self>) {
        let Some(p) = self.ops.gallery.as_mut().filter(|p| p.job.is_none()) else {
            return;
        };
        let paths: Vec<_> = p
            .items
            .iter()
            .enumerate()
            .filter(|(i, f)| f.dimensions.is_some() && (all || p.selected.contains(i)))
            .map(|(i, f)| (i, f.path.clone()))
            .collect();
        if paths.is_empty() {
            p.status = "Select a readable photo first.".into();
            cx.notify();
            return;
        }
        p.scan.notices = false;
        p.show_detections();
        for (i, _) in &paths {
            p.scan.hits.remove(i);
        }
        let total = paths.len();
        let job = Arc::new(Control::default());
        p.job = Some(job.clone());
        p.status = format!("Loading detectors for {total} photos…");
        cx.notify();
        let worker = job.clone();
        let (tx, rx) = async_channel::bounded(1);
        let task = cx.background_spawn(async move {
            let detectors = Detectors::load().map_err(|e| e.to_string())?;
            for (i, path) in paths {
                if worker.cancelled() {
                    break;
                }
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    if !crate::preview::available(&path)
                        || path.metadata().ok()?.len() > gallery::MAX
                    {
                        return None;
                    }
                    let img = crate::conversion::read_image(&path).ok()?;
                    if worker.cancelled() {
                        return None;
                    }
                    detectors.detect(&img).ok()
                }))
                .ok()
                .flatten();
                if worker.cancelled() || tx.send((i, result)).await.is_err() {
                    break;
                }
            }
            Ok::<_, String>(())
        });
        cx.spawn(async move |this, cx| {
            let mut scanned = 0;
            let mut skipped = 0;
            while let Ok((i, result)) = rx.recv().await {
                if this
                    .update(cx, |s, cx| {
                        if let Some(p) = s
                            .ops
                            .gallery
                            .as_mut()
                            .filter(|p| p.job.as_ref().is_some_and(|j| Arc::ptr_eq(j, &job)))
                        {
                            if let Some(hits) = result {
                                p.scan.hits.insert(i, hits);
                                scanned += 1;
                            } else {
                                skipped += 1;
                            }
                            p.status = format!("Analyzed {scanned} of {total} · {skipped} skipped");
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    return;
                }
            }
            let result = task.await;
            let _ = this.update(cx, |s, cx| {
                if let Some(p) = s
                    .ops
                    .gallery
                    .as_mut()
                    .filter(|p| p.job.as_ref().is_some_and(|j| Arc::ptr_eq(j, &job)))
                {
                    p.job = None;
                    if let Err(e) = result {
                        p.status = format!("Detector unavailable: {e}")
                    } else if job.cancelled() {
                        p.status = format!("Stopped · {scanned} photos analyzed")
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{Page, Workspace};
    use gpui::{Modifiers, TestAppContext};
    #[gpui::test]
    fn offline_detection_filters_and_collects(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("portrait.png");
        let original = include_bytes!("../../../../tests/fixtures/astronaut.png");
        std::fs::write(&path, original).unwrap();
        image::RgbImage::new(32, 16)
            .save(tmp.path().join("blank.png"))
            .unwrap();
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(tmp.path().into(), w, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("f3");
        cx.run_until_parked();
        ws.read_with(cx, |s, _| {
            assert!(s.ops.gallery.as_ref().unwrap().scan.hits.is_empty())
        });
        for id in ["detect", "detect-all", "detect-face"] {
            let pos = cx
                .debug_bounds(id)
                .unwrap_or_else(|| panic!("missing {id}"))
                .center();
            cx.simulate_click(pos, Modifiers::none());
            cx.run_until_parked();
        }
        ws.read_with(cx, |s, _| {
            let p = s.ops.gallery.as_ref().unwrap();
            assert!(p.page == Page::Detect);
            assert_eq!(p.scan.hits.len(), 2);
            assert_eq!(p.order.len(), 1);
            assert_eq!(p.items[p.focus.unwrap()].path, path);
        });
        let pos = cx.debug_bounds("detect-shelf").unwrap().center();
        cx.simulate_click(pos, Modifiers::none());
        cx.run_until_parked();
        assert!(cx.debug_bounds("shelf-copy").is_some());
        assert_eq!(std::fs::read(&path).unwrap(), original.as_slice());
    }
}
