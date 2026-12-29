//! Bounded, offline document extraction for the opt-in content index.
mod ocr;
mod office;
#[cfg(test)]
mod tests;
use filepika_core::operations::Control;
use image::GrayImage;
use ocr::Engine;
use std::{
    fs::File,
    io::{Cursor, Read},
    path::Path,
};

const MIB: usize = 1024 * 1024;
const MAX_INPUT: usize = 32 * MIB;
const MAX_TEXT: usize = MIB;
pub fn check_bundle() -> bool {
    Engine::new()
        .and_then(|engine| {
            engine.read(
                &GrayImage::from_pixel(300, 100, image::Luma([255])),
                &Control::default(),
            )
        })
        .is_ok()
}

#[derive(Default)]
pub struct Extractor {
    engine: Option<Result<Engine, std::io::Error>>,
    pub failed: bool,
}
impl Extractor {
    fn recognize(&mut self, pixels: &GrayImage, control: &Control) -> Option<String> {
        match self
            .engine
            .get_or_insert_with(Engine::new)
            .as_ref()
            .ok()
            .and_then(|engine| engine.read(pixels, control).ok())
        {
            Some(text) => Some(text),
            None => {
                self.failed = true;
                None
            }
        }
    }
    pub fn extract(&mut self, path: &Path, control: &Control) -> Option<String> {
        if control.cancelled() {
            return None;
        }
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        let limit = match ext.as_str() {
            "pdf" | "docx" | "xlsx" | "png" | "jpg" | "jpeg" | "bmp" | "tif" | "tiff" | "gif"
            | "webp" => MAX_INPUT,
            "txt" | "md" | "markdown" | "csv" | "tsv" | "log" | "json" | "jsonl" | "yaml"
            | "yml" | "toml" | "xml" | "html" | "htm" | "css" | "js" | "ts" | "jsx" | "tsx"
            | "rs" | "py" | "sh" | "ps1" | "go" | "java" | "cs" | "cpp" | "c" | "h" | "sql"
            | "ini" | "srt" | "vtt" => MAX_TEXT,
            _ => return None,
        };
        let file = File::open(path).ok()?;
        let meta = file.metadata().ok()?;
        if !meta.is_file() || meta.len() > limit as u64 {
            return None;
        }
        let mut bytes = Vec::new();
        file.take((limit + 1) as u64).read_to_end(&mut bytes).ok()?;
        if bytes.len() > limit {
            return None;
        }
        let text = match ext.as_str() {
            "pdf" => self.pdf(bytes, control)?,
            "docx" | "xlsx" => office::read(bytes, ext == "xlsx", control)?,
            _ if limit == MAX_TEXT => {
                if bytes.contains(&0) {
                    return None;
                }
                String::from_utf8(bytes).ok()?
            }
            _ => {
                let mut reader = image::ImageReader::new(Cursor::new(bytes))
                    .with_guessed_format()
                    .ok()?;
                let mut limits = image::Limits::default();
                limits.max_image_width = Some(12000);
                limits.max_image_height = Some(12000);
                limits.max_alloc = Some(128 * MIB as u64);
                reader.limits(limits);
                let image = reader.decode().ok()?;
                if u64::from(image.width()) * u64::from(image.height()) > 24_000_000 {
                    return None;
                }
                let mut gray = image.to_luma_alpha8();
                for p in gray.pixels_mut() {
                    p[0] = 255 - ((255 - p[0] as u16) * p[1] as u16 / 255) as u8;
                }
                self.recognize(
                    &image::DynamicImage::ImageLumaA8(gray).into_luma8(),
                    control,
                )?
            }
        };
        Some(text[..text.floor_char_boundary(MAX_TEXT.min(text.len()))].to_owned())
    }
    fn pdf(&mut self, data: Vec<u8>, control: &Control) -> Option<String> {
        use hayro::{PixmapSettings, RenderCache, hayro_syntax::Pdf, render};
        let doc = lopdf::Document::load_mem(&data).ok();
        if doc.as_ref().is_some_and(|d| d.is_encrypted()) {
            return None;
        }
        let pdf = Pdf::new(data).ok()?;
        let mut out = String::new();
        let cache = RenderCache::new();
        for (i, page) in pdf.pages().iter().take(100).enumerate() {
            if control.cancelled() {
                return None;
            }
            let mut text = doc
                .as_ref()
                .and_then(|d| d.extract_text(&[i as u32 + 1]).ok())
                .unwrap_or_default();
            if !text.chars().any(char::is_alphanumeric) {
                let (w, h) = page.render_dimensions();
                if !w.is_finite() || !h.is_finite() || w.min(h) <= 0. {
                    continue;
                }
                let scale = (2200. / w.max(h)).min(4.);
                if w.min(h) * scale < 1. {
                    continue;
                }
                let bitmap = render(
                    page,
                    &cache,
                    &Default::default(),
                    &Default::default(),
                    &PixmapSettings {
                        x_scale: scale,
                        y_scale: scale,
                        bg_color: hayro::vello_cpu::color::palette::css::WHITE,
                    },
                );
                let gray = bitmap
                    .data_as_u8_slice()
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|p| ((p[0] as u16 + 2 * p[1] as u16 + p[2] as u16) / 4) as u8)
                    .collect();
                let img = GrayImage::from_raw(bitmap.width().into(), bitmap.height().into(), gray)?;
                text = self.recognize(&img, control)?;
            }
            out.push_str(&text);
            out.push('\n');
            if out.len() >= MAX_TEXT {
                break;
            }
        }
        Some(out)
    }
}
