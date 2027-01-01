//! Folder-scoped photo catalog. Location and visual fingerprints never leave memory.
pub mod detect;
pub mod lens;
use crate::{
    conversion::{self, Kind},
    preview,
};
use image::{DynamicImage, RgbaImage};
use little_exif::{
    exif_tag::ExifTag as Tag, filetype::FileExtension, metadata::Metadata, rational::uR64,
};
use std::{
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

pub(crate) const MAX: u64 = 64 * 1024 * 1024;
pub const LIMIT: usize = 1000;

#[derive(Default, Clone)]
pub struct Details {
    pub artist: String,
    pub caption: String,
    pub captured: String,
    pub camera: String,
    pub settings: String,
    pub location: Option<(f64, f64)>,
}
fn rational(v: &uR64) -> Option<f64> {
    (v.denominator != 0).then(|| v.nominator as f64 / v.denominator as f64)
}
fn degrees(v: &[uR64]) -> Option<f64> {
    let [d, m, s] = v else { return None };
    let (d, m, s) = (rational(d)?, rational(m)?, rational(s)?);
    (m < 60. && s < 60.).then_some(d + m / 60. + s / 3600.)
}
fn date(s: &str) -> Option<String> {
    jiff::civil::DateTime::strptime("%Y:%m:%d %H:%M:%S", s.trim())
        .ok()
        .map(|d| d.strftime("%Y-%m-%d %H:%M:%S").to_string())
}
fn details(meta: &Metadata) -> Details {
    let mut d = Details::default();
    let (mut lat, mut lon, mut ns, mut ew) = (None, None, "", "");
    let mut camera = vec![];
    let mut settings = vec![];
    for tag in meta {
        match tag {
            Tag::Artist(v) => d.artist = v.clone(),
            Tag::ImageDescription(v) => d.caption = v.clone(),
            Tag::DateTimeOriginal(v) => d.captured = date(v).unwrap_or_default(),
            Tag::CreateDate(v) if d.captured.is_empty() => d.captured = date(v).unwrap_or_default(),
            Tag::Make(v) | Tag::Model(v) | Tag::LensModel(v) => camera.push(v.trim()),
            Tag::ISO(v) if !v.is_empty() => settings.push(format!("ISO {}", v[0])),
            Tag::FNumber(v) => {
                if let Some(n) = v.first().and_then(rational) {
                    settings.push(format!("f/{n:.1}"))
                }
            }
            Tag::FocalLength(v) => {
                if let Some(n) = v.first().and_then(rational) {
                    settings.push(format!("{n:.0} mm"))
                }
            }
            Tag::ExposureTime(v) => {
                if let Some(n) = v.first().and_then(rational).filter(|n| *n > 0.) {
                    settings.push(if n < 1. {
                        format!("1/{:.0} s", 1. / n)
                    } else {
                        format!("{n:.1} s")
                    })
                }
            }
            Tag::GPSLatitude(v) => lat = degrees(v),
            Tag::GPSLongitude(v) => lon = degrees(v),
            Tag::GPSLatitudeRef(v) => ns = v.trim_matches('\0').trim(),
            Tag::GPSLongitudeRef(v) => ew = v.trim_matches('\0').trim(),
            _ => (),
        }
    }
    if let (Some(y), Some(x)) = (lat, lon)
        && y <= 90.
        && x <= 180.
        && matches!(ns, "N" | "S")
        && matches!(ew, "E" | "W")
    {
        d.location = Some((
            if ns == "S" { -y } else { y },
            if ew == "W" { -x } else { x },
        ));
    }
    d.camera = camera.join(" ");
    d.settings = settings.join(" · ");
    d
}

#[derive(Clone)]
struct Fingerprint {
    hash: u64,
    mean: [u32; 3],
    ratio: f32,
}
impl Fingerprint {
    fn new(img: &DynamicImage) -> Self {
        let small = img.resize_exact(9, 8, image::imageops::FilterType::Triangle);
        let gray = small.to_luma8();
        let mut hash = 0;
        for row in gray.rows() {
            let mut last = None;
            for p in row {
                if let Some(prev) = last {
                    hash = (hash << 1) | u64::from(prev > p[0]);
                }
                last = Some(p[0]);
            }
        }
        let mut mean = [0u32; 3];
        for p in small.to_rgb8().pixels() {
            for i in 0..3 {
                mean[i] += u32::from(p[i]);
            }
        }
        Self {
            hash,
            mean: mean.map(|n| n / 72),
            ratio: img.width() as f32 / img.height() as f32,
        }
    }
    fn similar(&self, b: &Self) -> bool {
        (self.hash ^ b.hash).count_ones() <= 6
            && (self.ratio / b.ratio - 1.).abs() < 0.1
            && self
                .mean
                .iter()
                .zip(b.mean)
                .all(|(a, b)| a.abs_diff(b) <= 26)
    }
}
#[derive(Clone)]
pub struct Item {
    pub path: PathBuf,
    pub kind: Kind,
    pub bytes: u64,
    pub date: String,
    pub info: Details,
    pub dimensions: Option<(u32, u32)>,
    fingerprint: Option<Fingerprint>,
    pub group: Option<usize>,
}
impl Item {
    pub fn editable(&self) -> bool {
        self.dimensions.is_some()
            && matches!(
                self.path
                    .extension()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase()
                    .as_str(),
                "jpg" | "jpeg"
            )
    }
}
pub fn supported(p: &Path) -> bool {
    matches!(
        conversion::kind(p),
        Some(Kind::Image | Kind::Video | Kind::Audio)
    )
}
pub fn read(path: PathBuf) -> Option<(Item, Option<RgbaImage>)> {
    if !preview::available(&path) {
        return None;
    }
    let m = path.metadata().ok()?;
    let kind = conversion::kind(&path)?;
    let mut item = Item {
        path,
        kind,
        bytes: m.len(),
        date: m
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|s| crate::recovery::date(s.as_secs()))
            .unwrap_or_default(),
        info: Details::default(),
        dimensions: None,
        fingerprint: None,
        group: None,
    };
    if kind != Kind::Image || item.bytes > MAX {
        return Some((item, None));
    }
    let img = conversion::read_image(&item.path).ok()?;
    item.dimensions = Some((img.width(), img.height()));
    if let Ok(meta) = Metadata::new_from_path(&item.path) {
        item.info = details(&meta);
        if !item.info.captured.is_empty() {
            item.date = item.info.captured.clone();
        }
    }
    let small = img.thumbnail(176, 120);
    item.fingerprint = Some(Fingerprint::new(&small));
    Some((item, Some(small.to_rgba8())))
}
pub fn group(items: &mut [Item]) -> usize {
    let mut count = 0;
    for i in 0..items.len() {
        if items[i].group.is_some() {
            continue;
        }
        let (left, right) = items.split_at_mut(i + 1);
        let item = &mut left[i];
        let Some(hash) = &item.fingerprint else {
            continue;
        };
        for other in right {
            if other.group.is_none() && other.fingerprint.as_ref().is_some_and(|f| hash.similar(f))
            {
                if item.group.is_none() {
                    count += 1;
                    item.group = Some(count);
                }
                other.group = item.group;
            }
        }
    }
    count
}

pub fn edit_copy(path: &Path, artist: &str, caption: &str, taken: &str) -> io::Result<PathBuf> {
    if !preview::available(path) {
        return Err(io::Error::other("File unavailable"));
    }
    if [artist, caption]
        .iter()
        .any(|s| s.len() > 512 || s.chars().any(char::is_control))
    {
        return Err(io::Error::other(
            "Use single-line EXIF values up to 512 bytes.",
        ));
    }
    let mut data = Vec::new();
    fs::File::open(path)?.take(MAX + 1).read_to_end(&mut data)?;
    if data.len() > MAX as usize || !data.starts_with(&[255, 216, 255]) {
        return Err(io::Error::other("Choose a JPEG up to 64 MiB."));
    }
    let mut meta = match Metadata::new_from_vec(&data, FileExtension::JPEG) {
        Ok(v) => v,
        Err(_) if !data.windows(6).any(|w| w == b"Exif\0\0") => Metadata::new(),
        Err(e) => return Err(e),
    };
    for (value, tag) in [
        (artist, Tag::Artist(artist.to_string())),
        (caption, Tag::ImageDescription(caption.to_string())),
    ] {
        if value.is_empty() {
            meta.remove_tag(tag);
        } else {
            meta.set_tag(tag);
        }
    }
    if taken.trim().is_empty() {
        meta.remove_tag(Tag::DateTimeOriginal(String::new()));
    } else {
        let date = jiff::civil::DateTime::strptime("%Y-%m-%d %H:%M:%S", taken.trim())
            .map_err(|_| io::Error::other("Use YYYY-MM-DD HH:MM:SS for capture time."))?;
        meta.set_tag(Tag::DateTimeOriginal(
            date.strftime("%Y:%m:%d %H:%M:%S").to_string(),
        ));
    }
    meta.write_to_vec(&mut data, FileExtension::JPEG)?;
    let check = details(&Metadata::new_from_vec(&data, FileExtension::JPEG)?);
    if check.caption != caption
        || check.artist != artist
        || (!taken.is_empty() && check.captured != taken.trim())
    {
        return Err(io::Error::other("Could not verify edited EXIF fields."));
    }
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("No parent folder"))?;
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
    tmp.write_all(&data)?;
    tmp.flush()?;
    for n in 1..=999 {
        let suffix = if n == 1 {
            String::new()
        } else {
            format!(" {n}")
        };
        let dest = parent.join(format!("{stem} - edited{suffix}.jpg"));
        match tmp.persist_noclobber(&dest) {
            Ok(_) => return Ok(dest),
            Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => tmp = e.file,
            Err(e) => return Err(e.error),
        }
    }
    Err(io::Error::other("No available copy name."))
}

// Equirectangular projection of Natural Earth 1:110m land, quantized to 1/4 degree.
pub fn map() -> RgbaImage {
    let mut img = RgbaImage::from_pixel(1440, 720, image::Rgba([20, 38, 60, 255]));
    for line in include_str!("../assets/land-110m.json").lines() {
        let ring: Vec<[i32; 2]> = serde_json::from_str(line).expect("bundled polygon");
        let mut xs = Vec::new();
        for y in 0..720 {
            xs.clear();
            for pair in ring.windows(2) {
                let [x0, y0] = pair[0];
                let [x1, y1] = pair[1];
                if (y0 <= y) != (y1 <= y) {
                    xs.push(x0 + (x1 - x0) * (y - y0) / (y1 - y0));
                }
            }
            xs.sort_unstable();
            for edge in xs.as_chunks::<2>().0 {
                for x in edge[0].max(0)..edge[1].min(1440) {
                    img.put_pixel(x as u32, y as u32, image::Rgba([64, 109, 114, 255]));
                }
            }
        }
    }
    img
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exif_copy_preserves_original_and_existing_files() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("shot.jpg");
        image::RgbImage::from_pixel(120, 80, image::Rgb([80, 90, 140]))
            .save(&path)
            .unwrap();
        let before = fs::read(&path).unwrap();
        let time = "2025-06-07 12:15:09";
        let copy = edit_copy(&path, "Artist", "Beach", time).unwrap();
        let next = edit_copy(&path, "New", "Second", time).unwrap();
        assert_ne!(copy, next);
        assert_eq!(before, fs::read(&path).unwrap());
        let item = read(copy.clone()).unwrap().0;
        assert_eq!(item.date, time);
        assert_eq!(item.info.artist, "Artist");
        assert_eq!(item.info.caption, "Beach");
        assert_eq!(
            image::open(copy).unwrap().to_rgb8(),
            image::open(&path).unwrap().to_rgb8()
        );
        assert!(edit_copy(&path, "", "", "2026-02-31 00:00:00").is_err());
    }
    #[test]
    fn gps_signs_ranges_and_land() {
        let mut m = Metadata::new();
        let coords = |a| {
            [a, 30, 0]
                .map(|n| uR64 {
                    nominator: n,
                    denominator: 1,
                })
                .to_vec()
        };
        m.set_tag(Tag::GPSLatitude(coords(35)));
        m.set_tag(Tag::GPSLatitudeRef("S".into()));
        m.set_tag(Tag::GPSLongitude(coords(122)));
        m.set_tag(Tag::GPSLongitudeRef("W".into()));
        assert_eq!(details(&m).location, Some((-35.5, -122.5)));
        m.set_tag(Tag::GPSLatitude(coords(99)));
        assert_eq!(details(&m).location, None);
        let land = map();
        assert_ne!(land.get_pixel(760, 268), land.get_pixel(150, 360));
    }
    #[test]
    fn similar_groups_are_color_aware() {
        let dir = tempfile::tempdir().unwrap();
        let mut items = vec![];
        for (n, red) in [10, 15, 230].into_iter().enumerate() {
            let p = dir.path().join(format!("{n}.png"));
            image::RgbImage::from_pixel(80, 80, image::Rgb([red, 0, 0]))
                .save(&p)
                .unwrap();
            items.push(read(p).unwrap().0);
        }
        assert_eq!(group(&mut items), 1);
        assert_eq!(items[0].group, Some(1));
        assert_eq!(items[1].group, Some(1));
        assert_eq!(items[2].group, None);
    }
}
