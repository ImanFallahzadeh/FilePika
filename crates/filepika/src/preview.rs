use super::*;
use image::{ImageDecoder, ImageReader};
use std::{
    collections::{HashSet, VecDeque},
    fs,
    io::{BufReader, Read},
    path::Path,
    sync::Arc,
};

#[derive(Clone)]
pub(super) enum Content {
    Picture(Arc<RenderImage>, u32, u32),
    Text(Arc<str>, bool),
    Unavailable,
}

pub(super) fn picture(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "tif" | "tiff"
    )
}

fn checked_file(path: &Path) -> Option<(fs::File, fs::Metadata)> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & (0x400 | 0x1000) != 0 {
            return None;
        }
    }
    let file = fs::File::open(path).ok()?;
    Some((file, meta))
}
pub(super) fn available(path: &Path) -> bool {
    checked_file(path).is_some()
}
fn decode(path: &Path, large: bool) -> Option<Content> {
    let (file, meta) = checked_file(path)?;
    if !picture(path) {
        if !large {
            return None;
        }
        let mut buf = vec![];
        file.take(8193).read_to_end(&mut buf).ok()?;
        let truncated = buf.len() > 8192;
        buf.truncate(8192);
        let text = match std::str::from_utf8(&buf) {
            Ok(s) => s,
            Err(e) if truncated && e.error_len().is_none() => {
                std::str::from_utf8(&buf[..e.valid_up_to()]).ok()?
            }
            _ => return None,
        };
        if text
            .chars()
            .any(|ch| ch.is_control() && !matches!(ch, '\r' | '\n' | '\t'))
        {
            return None;
        }
        return Some(Content::Text(text.into(), truncated));
    }
    scaled_picture(file, meta, if large { 800 } else { 160 }, 0)
}
pub(super) fn full_picture(path: &Path, rotation: u8) -> Option<Content> {
    let (file, meta) = checked_file(path)?;
    scaled_picture(file, meta, 3072, rotation)
}
fn scaled_picture(file: fs::File, meta: fs::Metadata, edge: u32, rotation: u8) -> Option<Content> {
    if meta.len() > 64 * 1024 * 1024 {
        return None;
    }
    let mut reader = ImageReader::new(BufReader::new(file))
        .with_guessed_format()
        .ok()?;
    if !matches!(
        reader.format()?,
        image::ImageFormat::Png
            | image::ImageFormat::Jpeg
            | image::ImageFormat::Gif
            | image::ImageFormat::WebP
            | image::ImageFormat::Bmp
            | image::ImageFormat::Tiff
    ) {
        return None;
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().ok()?;
    if decoder.total_bytes() > 100 * 1024 * 1024 {
        return None;
    }
    let orientation = decoder.orientation().ok();
    let mut decoded = image::DynamicImage::from_decoder(decoder).ok()?;
    if let Some(orientation) = orientation {
        decoded.apply_orientation(orientation);
    }
    let (w, h) = (decoded.width(), decoded.height());

    let mut scaled = if w.max(h) > edge {
        decoded.thumbnail(edge, edge)
    } else {
        decoded
    }
    .into_rgba8();
    scaled = match rotation % 4 {
        1 => image::imageops::rotate90(&scaled),
        2 => image::imageops::rotate180(&scaled),
        3 => image::imageops::rotate270(&scaled),
        _ => scaled,
    };
    for pixel in scaled.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Some(Content::Picture(
        Arc::new(RenderImage::new(vec![image::Frame::new(scaled)])),
        w,
        h,
    ))
}

// Listing indices stay stable across filtering. A refresh always gets a new generation.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Key {
    tab: usize,
    generation: u64,
    index: usize,
    large: bool,
}
#[derive(Default)]
pub(super) struct Cache {
    pending: HashSet<Key>,
    pub(super) thumb_limit: usize,
    thumbs: VecDeque<(Key, Content)>,
    previews: VecDeque<(Key, Content)>,
}
impl Browser {
    pub(super) fn content(
        &mut self,
        i: usize,
        large: bool,
        cx: &mut Context<Self>,
    ) -> Option<Content> {
        let tab = self.current();
        let index = tab.visible[i];
        let entry = &tab.listing.entries[index];
        if entry.folder || entry.size.is_none() || (!large && !picture(&entry.path)) {
            return Some(Content::Unavailable);
        }
        let key = Key {
            tab: tab.id,
            generation: tab.generation,
            index,
            large,
        };
        let cache = if large {
            &self.media.previews
        } else {
            &self.media.thumbs
        };
        if let Some((_, value)) = cache.iter().find(|(k, _)| *k == key) {
            return Some(value.clone());
        }
        // Reserve one worker for selection changes. Completion redraws the visible range,
        // so scrolling past a large directory never queues work for every skipped row.
        if self.media.pending.len() >= if large { 3 } else { 2 } {
            return None;
        }
        let path = entry.path.clone();
        if !self.media.pending.insert(key) {
            return None;
        }
        let task = cx
            .background_spawn(async move { decode(&path, large).unwrap_or(Content::Unavailable) });
        cx.spawn(async move |this, cx| {
            let value = task.await;
            let _ = this.update(cx, |s, cx| {
                s.media.pending.remove(&key);
                if s.tabs
                    .iter()
                    .any(|t| t.id == key.tab && t.generation == key.generation)
                {
                    let (cache, limit) = if large {
                        (&mut s.media.previews, 4)
                    } else {
                        (&mut s.media.thumbs, s.media.thumb_limit.max(256))
                    };
                    cache.push_back((key, value));
                    while cache.len() > limit {
                        if let Some((_, Content::Picture(image, ..))) = cache.pop_front() {
                            cx.drop_image(image, None);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        None
    }
}

#[cfg(test)]
mod tests {
    use super::{Browser, Content, Path, decode, fs};
    use gpui::{Modifiers, TestAppContext};
    #[test]
    fn text_and_binary_limits() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("sample.txt");
        fs::write(&path, format!("{}🦀", "x".repeat(8191))).unwrap();
        assert!(matches!(decode(&path,true),Some(Content::Text(t,true)) if t.len()==8191));
        fs::write(&path, b"abc\0def").unwrap();
        assert!(decode(&path, true).is_none());
        let broken = tmp.path().join("broken.png");
        fs::write(&broken, b"not an image").unwrap();
        assert!(decode(&broken, true).is_none());
        assert!(decode(tmp.path(), true).is_none());
    }

    fn sample(path: &Path) {
        image::RgbaImage::from_pixel(320, 160, image::Rgba([12, 34, 56, 255]))
            .save(path)
            .unwrap();
    }
    #[test]
    fn thumbnail_preserves_ratio_and_bgra_order() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("sample.PNG");
        sample(&path);
        let Some(Content::Picture(pic, 320, 160)) = decode(&path, false) else {
            panic!("missing thumbnail")
        };
        let data = pic.as_bytes(0).unwrap();
        assert_eq!(data.len(), 160 * 80 * 4);
        assert_eq!(&data[..4], &[56, 34, 12, 255]);
    }

    #[gpui::test]
    fn refresh_reloads_previews_and_thumbnails(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("a.png");
        sample(&path);
        let (app, cx) = cx.add_window_view(|w, cx| Browser::new(tmp.path().to_owned(), w, cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("down alt-p");
        cx.run_until_parked();
        app.read_with(cx, |s, _| {
            assert!(matches!(
                s.media.previews.back(),
                Some((_, Content::Picture(..)))
            ))
        });
        fs::write(path, "broken").unwrap();
        cx.simulate_keystrokes("f5");
        cx.run_until_parked();
        cx.simulate_keystrokes("down");
        cx.run_until_parked();
        app.read_with(cx, |s, _| {
            for cache in [&s.media.thumbs, &s.media.previews] {
                let (key, value) = cache.back().unwrap();
                assert_eq!(key.generation, s.current().generation);
                assert!(matches!(value, Content::Unavailable));
            }
        });
    }

    #[gpui::test]
    fn grid_navigation_preview_and_tab_state(cx: &mut TestAppContext) {
        let tmp = tempfile::tempdir().unwrap();
        sample(&tmp.path().join("a.png"));
        for n in 0..24 {
            fs::write(tmp.path().join(format!("b{n}.txt")), "hello").unwrap();
        }
        let (app, cx) = cx.add_window_view(|w, cx| Browser::new(tmp.path().to_owned(), w, cx));
        cx.run_until_parked();
        for id in ["grid-toggle", "preview-toggle", "row-0"] {
            let pos = cx.debug_bounds(id).unwrap().center();
            cx.simulate_click(pos, Modifiers::none());
            cx.run_until_parked();
        }
        assert!(cx.debug_bounds("preview-body").is_some());
        let cols = app.read_with(cx, |s, _| {
            assert!(s.current().grid && s.current().preview);
            assert!(matches!(
                s.media.previews.back(),
                Some((_, Content::Picture(_, 320, 160)))
            ));
            assert!(matches!(
                s.media.thumbs.back(),
                Some((_, Content::Picture(..)))
            ));
            s.current().columns
        });
        assert!(cols > 1);
        let first = cx.debug_bounds("row-0").unwrap().center();
        let next = cx.debug_bounds("row-1").unwrap().center();
        assert!(next.x > first.x && next.y == first.y);
        cx.simulate_keystrokes("right");
        cx.run_until_parked();
        app.read_with(cx,|s,_|assert!(matches!(s.media.previews.back(),Some((_,Content::Text(text,false))) if &**text=="hello")));
        cx.simulate_keystrokes("shift-down");
        cx.run_until_parked();
        app.read_with(cx, |s, _| assert_eq!(s.current().marked.len(), cols + 1));
        cx.simulate_keystrokes("ctrl-t");
        cx.run_until_parked();
        app.read_with(cx, |s, _| {
            assert!(!s.current().grid && !s.current().preview)
        });
        cx.simulate_keystrokes("ctrl-1");
        cx.run_until_parked();
        app.read_with(cx, |s, _| assert!(s.current().grid && s.current().preview));
        cx.simulate_keystrokes("ctrl-g alt-p");
        cx.run_until_parked();
        app.read_with(cx, |s, _| {
            assert!(!s.current().grid && !s.current().preview)
        });
    }
}
