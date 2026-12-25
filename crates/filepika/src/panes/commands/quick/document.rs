use gpui::RenderImage;
use hayro::{PixmapSettings, RenderCache, hayro_syntax::Pdf, render};
use std::{
    io::Read,
    path::Path,
    sync::{Arc, OnceLock},
};
use syntect::{easy::HighlightLines, highlighting::ThemeSet, parsing::SyntaxSet};

pub struct Code {
    pub text: String,
    pub runs: Vec<(std::ops::Range<usize>, u32)>,
    pub label: String,
}

pub fn code(path: &Path) -> Result<Code, String> {
    const LIMIT: usize = 64 * 1024;
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take((LIMIT + 1) as u64).read_to_end(&mut bytes))
        .map_err(|e| e.to_string())?;
    let mut clipped = bytes.len() > LIMIT;
    bytes.truncate(LIMIT);
    let input = match std::str::from_utf8(&bytes) {
        Ok(s) => s,
        Err(e) if clipped && e.error_len().is_none() => {
            std::str::from_utf8(&bytes[..e.valid_up_to()]).unwrap()
        }
        _ => return Err("No preview for this file type.".into()),
    };
    if input
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\t' | '\n' | '\r'))
    {
        return Err("Binary file · no text preview.".into());
    }
    static SYNTAX: OnceLock<SyntaxSet> = OnceLock::new();
    static THEMES: OnceLock<ThemeSet> = OnceLock::new();
    let set = SYNTAX.get_or_init(SyntaxSet::load_defaults_newlines);
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_lowercase();
    let syntax = set
        .find_syntax_by_extension(match ext.as_str() {
            "ts" | "tsx" | "jsx" | "mjs" => "js",
            other => other,
        })
        .or_else(|| {
            set.find_syntax_by_first_line(
                input
                    .lines()
                    .next()
                    .unwrap_or("")
                    .chars()
                    .take(256)
                    .collect::<String>()
                    .as_str(),
            )
        })
        .unwrap_or_else(|| set.find_syntax_plain_text());
    let theme = &THEMES.get_or_init(ThemeSet::load_defaults).themes["base16-ocean.dark"];
    let mut highlighter = HighlightLines::new(syntax, theme);
    let mut runs = Vec::new();
    let mut text = String::new();
    for (i, line) in input.split_inclusive('\n').enumerate() {
        if i >= 1200 {
            clipped = true;
            break;
        }
        let start = text.len();
        text.push_str(&format!("{:>4}   ", i + 1));
        runs.push((start..text.len(), 0x8899ad));
        if line.len() > 4096 {
            text.extend(line.chars().take(2048));
            text.push_str("…\n");
            clipped = true;
            continue;
        }
        let line = line.replace('\t', "    ").replace('\r', "");
        match highlighter.highlight_line(&line, set) {
            Ok(parts) => {
                for (style, piece) in parts {
                    let start = text.len();
                    text.push_str(piece);
                    let c = style.foreground;
                    runs.push((start..text.len(), u32::from_be_bytes([0, c.r, c.g, c.b])));
                }
            }
            Err(_) => text.push_str(&line),
        }
    }
    if text.is_empty() {
        text = "Empty file".into();
    }
    Ok(Code {
        text,
        runs,
        label: format!(
            "{}{}",
            syntax.name,
            if clipped { " · truncated" } else { "" }
        ),
    })
}

pub fn open_pdf(path: &Path) -> Result<Pdf, String> {
    const MAX: u64 = 128 * 1024 * 1024;
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    if file.metadata().map_err(|e| e.to_string())?.len() > MAX {
        return Err("PDF exceeds the 128 MiB preview limit.".into());
    }
    let mut data = Vec::new();
    file.take(MAX + 1)
        .read_to_end(&mut data)
        .map_err(|e| e.to_string())?;
    if data.len() as u64 > MAX {
        return Err("PDF too large.".into());
    }
    let pdf =
        Pdf::new(data).map_err(|_| "Cannot open this PDF. It may be protected or damaged.")?;
    Ok(pdf)
}

pub fn page(pdf: &Pdf, index: usize) -> Result<(Arc<RenderImage>, usize), String> {
    let pages = pdf.pages();
    let page = pages.get(index).ok_or("Page unavailable.")?;
    let (width, height) = page.render_dimensions();
    if !width.is_finite() || !height.is_finite() || width <= 0. || height <= 0. {
        return Err("Invalid page size.".into());
    }
    let scale = (2200.0 / width.max(height)).min(4.0);
    if width.min(height) * scale < 1.0 {
        return Err("Unsupported page dimensions.".into());
    }
    let bitmap = render(
        page,
        &RenderCache::new(),
        &Default::default(),
        &Default::default(),
        &PixmapSettings {
            x_scale: scale,
            y_scale: scale,
            bg_color: hayro::vello_cpu::color::palette::css::WHITE,
        },
    );
    let mut pixels = bitmap.data_as_u8_slice().to_vec();
    for p in pixels.as_chunks_mut::<4>().0 {
        p.swap(0, 2);
    }
    let rgba = image::RgbaImage::from_raw(bitmap.width().into(), bitmap.height().into(), pixels)
        .ok_or("Cannot render page.")?;
    Ok((
        Arc::new(RenderImage::new(vec![image::Frame::new(rgba)])),
        pages.len(),
    ))
}
