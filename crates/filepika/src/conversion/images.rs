use super::*;
use image::{
    DynamicImage, ImageDecoder, ImageEncoder, ImageReader, RgbaImage, imageops::FilterType,
};
use std::io::Write;

pub struct Preview {
    pub before: RgbaImage,
    pub after: RgbaImage,
    pub input: (u32, u32, u64),
    pub output: (u32, u32, u64),
}

pub(crate) fn read(path: &Path) -> io::Result<DynamicImage> {
    let mut reader = ImageReader::open(path)?.with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(384 * 1024 * 1024);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(io::Error::other)?;
    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > 64_000_000 {
        return Err(io::Error::other("Image exceeds the 64 megapixel limit."));
    }
    let orientation = decoder.orientation().map_err(io::Error::other)?;
    let mut image = DynamicImage::from_decoder(decoder).map_err(io::Error::other)?;
    image.apply_orientation(orientation);
    Ok(image)
}

fn transform(mut image: DynamicImage, opts: Options) -> DynamicImage {
    if let Some((a, b)) = opts.crop {
        let (w, h) = (image.width(), image.height());
        let cw = w.min(h * a / b).max(1);
        let ch = h.min(w * b / a).max(1);
        image = image.crop_imm((w - cw) / 2, (h - ch) / 2, cw, ch);
    }
    if opts.max_edge != 0 && image.width().max(image.height()) > opts.max_edge {
        image = image.resize(opts.max_edge, opts.max_edge, FilterType::Lanczos3);
    }
    if opts.format == Jpg && image.color().has_alpha() {
        let mut white = RgbaImage::from_pixel(image.width(), image.height(), image::Rgba([255; 4]));
        image::imageops::overlay(&mut white, &image.to_rgba8(), 0, 0);
        return DynamicImage::ImageRgba8(white);
    }
    image
}
fn encode(image: &DynamicImage, path: &Path, opts: Options) -> io::Result<()> {
    let mut out = fs::File::create_new(path)?;
    let (w, h) = (image.width(), image.height());
    match opts.format {
        Webp => {
            if w > 16383 || h > 16383 {
                return Err(io::Error::other(
                    "Resize the image below 16384 pixels for WebP.",
                ));
            }
            let rgba = image.to_rgba8();
            let bytes = webp::Encoder::from_rgba(&rgba, w, h)
                .encode_simple(false, f32::from(opts.quality))
                .map_err(|_| io::Error::other("WebP encoding failed."))?;
            out.write_all(&bytes)?;
        }
        Jpg => image::codecs::jpeg::JpegEncoder::new_with_quality(out, opts.quality)
            .encode_image(&image.to_rgb8())
            .map_err(io::Error::other)?,
        Avif => image::codecs::avif::AvifEncoder::new_with_speed_quality(out, 8, opts.quality)
            .write_image(&image.to_rgba8(), w, h, image::ExtendedColorType::Rgba8)
            .map_err(io::Error::other)?,
        _ => {
            let format = match opts.format {
                Png => image::ImageFormat::Png,
                Tiff => image::ImageFormat::Tiff,
                Bmp => image::ImageFormat::Bmp,
                _ => unreachable!(),
            };
            image.write_to(&mut out, format).map_err(io::Error::other)?;
        }
    }
    Ok(())
}
pub(super) fn convert(path: &Path, out: &Path, opts: Options, job: &Job) -> io::Result<()> {
    let image = read(path)?;
    job.progress(0.25);
    job.check()?;
    let image = transform(image, opts);
    job.progress(0.55);
    job.check()?;
    encode(&image, out, opts)
}
fn thumbnail(image: &DynamicImage) -> RgbaImage {
    let mut pixels = image.thumbnail(480, 260).into_rgba8();
    for p in pixels.pixels_mut() {
        p.0.swap(0, 2);
    }
    pixels
}
pub(super) fn preview(path: &Path, opts: Options, job: &Job) -> io::Result<Preview> {
    let original = read(path)?;
    let input = (original.width(), original.height(), path.metadata()?.len());
    let before = thumbnail(&original);
    job.check()?;
    let result = transform(original, opts);
    let dir = tempfile::tempdir()?;
    let output_path = dir
        .path()
        .join(format!("preview.{}", opts.format.extension()));
    encode(&result, &output_path, opts)?;
    job.check()?;
    let output = (
        result.width(),
        result.height(),
        output_path.metadata()?.len(),
    );
    let after = if opts.format == Avif {
        thumbnail(&result)
    } else {
        drop(result);
        thumbnail(&read(&output_path)?)
    };
    Ok(Preview {
        before,
        after,
        input,
        output,
    })
}
