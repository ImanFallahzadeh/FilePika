use super::*;
use lens::Mode as MatchMode;

#[derive(Default)]
pub(super) struct Search {
    pub(super) index: lens::Index,
    pub(super) scores: Vec<Option<u8>>,
    reference: usize,
    mode: MatchMode,
    pub(super) close_only: bool,
}

impl Panel {
    pub(super) fn find_similar(&mut self, id: usize) {
        let scores = self.lens.index.scores(id, self.lens.mode);
        if scores.is_empty() {
            self.status = "Lens needs a readable photo. Select a different image.".into();
            return;
        }
        self.page = Page::Lens;
        self.lens.reference = id;
        self.lens.scores = scores;
        self.rank();
    }
    fn rank(&mut self) {
        let min = if self.lens.close_only { 85 } else { 0 };
        self.order = self
            .lens
            .scores
            .iter()
            .enumerate()
            .filter_map(|(id, score)| score.is_some_and(|s| s >= min).then_some(id))
            .collect();
        self.order
            .sort_by_key(|&id| std::cmp::Reverse(self.lens.scores[id]));
        self.scroll = Some(UniformListScrollHandle::new());
        self.choose(self.order.first().copied());
    }
    pub(super) fn lens_bar(&self, t: Palette, cx: &mut Context<Workspace>) -> Div {
        let query = self.lens.reference;
        let mut bar = row().p_2().rounded_lg().bg(rgb(t.rail));
        if let Some(pic) = &self.thumbs[query] {
            bar = bar.child(
                img(pic.clone())
                    .w(px(84.))
                    .h(px(64.))
                    .object_fit(ObjectFit::Contain),
            );
        }
        bar.child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap_1()
                .child(
                    div()
                        .truncate()
                        .font_weight(FontWeight::BOLD)
                        .child(format!("Reference · {}", name(&self.items[query]))),
                )
                .child(
                    row()
                        .flex_wrap()
                        .children(
                            [
                                ("lens-balanced", "Balanced", MatchMode::Balanced),
                                ("lens-color", "Color", MatchMode::Color),
                                ("lens-layout", "Layout", MatchMode::Layout),
                            ]
                            .map(|(id, label, mode)| {
                                button(id, label, t)
                                    .when(self.lens.mode == mode, |b| b.bg(rgb(t.active)))
                                    .on_click(cx.listener(move |s, _, _, cx| {
                                        if let Some(p) = &mut s.ops.gallery {
                                            p.lens.mode = mode;
                                            p.find_similar(p.lens.reference);
                                            cx.notify();
                                        }
                                    }))
                            }),
                        )
                        .child(
                            button(
                                "lens-filter",
                                if self.lens.close_only {
                                    "Show all"
                                } else {
                                    "85% or higher"
                                },
                                t,
                            )
                            .when(self.lens.close_only, |b| b.bg(rgb(t.active)))
                            .on_click(cx.listener(|s, _, _, cx| {
                                if let Some(p) = &mut s.ops.gallery {
                                    p.lens.close_only = !p.lens.close_only;
                                    p.rank();
                                    cx.notify();
                                }
                            })),
                        ),
                )
                .child(hint(
                    "Visual similarity · 100% can still mean different files",
                    t,
                )),
        )
    }
}
impl Workspace {
    pub(super) fn collect_matches(&mut self, cx: &mut Context<Self>) {
        let Some(p) = &self.ops.gallery else { return };
        let paths = p
            .order
            .iter()
            .filter(|i| p.selected.contains(i))
            .map(|&i| p.items[i].path.clone())
            .collect();
        self.close_gallery(cx);
        self.show_shelf(false, cx);
        self.ops.shelf.add(paths, cx);
    }
}
#[cfg(test)]
mod tests {
    use super::{MatchMode, Page, Workspace};
    use gpui::{Modifiers, MouseButton, TestAppContext};
    use image::{Rgb, RgbImage};
    #[gpui::test]
    fn lone_reference_and_no_results(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        RgbImage::from_pixel(1, 1, Rgb([0, 0, 255]))
            .save(tmp.path().join("only.png"))
            .unwrap();
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(tmp.path().into(), w, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("f3");
        cx.run_until_parked();
        cx.simulate_keystrokes("l");
        cx.run_until_parked();
        ws.read_with(cx, |s, _| {
            let p = s.ops.gallery.as_ref().unwrap();
            assert!(p.page == Page::Lens);
            assert!(p.order.is_empty() && p.selected.is_empty() && p.focus.is_none());
        });
        assert!(cx.debug_bounds("lens-filter").is_some());
        assert!(cx.debug_bounds("lens-shelf").is_none());
    }
    #[gpui::test]
    fn lens_context_filter_and_shelf(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        for (name, rgb) in [
            ("a.png", [0, 0, 255]),
            ("b.png", [255, 0, 0]),
            ("c.png", [255, 0, 0]),
        ] {
            RgbImage::from_pixel(32, 32, Rgb(rgb))
                .save(tmp.path().join(name))
                .unwrap();
        }
        let (ws, cx) = cx.add_window_view(|w, cx| Workspace::new(tmp.path().into(), w, cx));
        cx.run_until_parked();
        let pos = cx.debug_bounds("row-1").unwrap().center();
        cx.simulate_mouse_down(pos, MouseButton::Right, Modifiers::none());
        cx.simulate_mouse_up(pos, MouseButton::Right, Modifiers::none());
        cx.run_until_parked();
        let mut click = |id: &'static str| {
            let pos = cx.debug_bounds(id).unwrap().center();
            cx.simulate_click(pos, Modifiers::none());
            cx.run_until_parked();
        };
        for id in [
            "menu-FilePika Lens",
            "lens-color",
            "lens-filter",
            "lens-again",
        ] {
            click(id)
        }
        ws.read_with(cx, |s, _| {
            let p = s.ops.gallery.as_ref().unwrap();
            assert!(p.page == Page::Lens);
            assert_eq!(p.lens.reference, 2);
            assert_eq!(p.lens.mode, MatchMode::Color);
            assert_eq!(p.order, vec![1]);
            assert_eq!(p.lens.scores[1], Some(100));
        });
        let pos = cx.debug_bounds("lens-shelf").unwrap().center();
        cx.simulate_click(pos, Modifiers::none());
        cx.run_until_parked();
        assert!(cx.debug_bounds("shelf-copy").is_some());
        ws.read_with(cx, |s, _| assert!(s.ops.gallery.is_none()));
    }
}
