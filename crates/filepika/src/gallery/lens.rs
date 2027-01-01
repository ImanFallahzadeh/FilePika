//! Folder-local visual search. Learn a small vocabulary of color and texture
//! patches on the scan worker, then rank in memory without reopening the files.
use filepika_core::operations::Control;
use image::RgbaImage;

const SIDE: usize = 8;
const N: usize = SIDE * SIDE;
const WORDS: usize = 16;
type Patch = [f32; 4];

#[derive(Default, Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    #[default]
    Balanced,
    Color,
    Layout,
}
pub struct Photo {
    grid: [Patch; N],
    words: [f32; WORDS],
    luminance: [f32; N],
}
fn dist(a: &Patch, b: &Patch) -> f32 {
    (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2) + (a[3] - b[3]).powi(2)
}
fn light(p: &Patch) -> f32 {
    0.299 * p[0] + 0.587 * p[1] + 0.114 * p[2]
}
impl Photo {
    pub fn new(thumb: &RgbaImage) -> Self {
        let mut grid = [[0.; 4]; N];
        // Sample a fixed number of pixels even for extreme aspect ratios.
        for (i, p) in grid.iter_mut().enumerate() {
            let mut square = 0.;
            for y in 0..4 {
                for x in 0..4 {
                    let sx = (2 * (i % SIDE * 4 + x) + 1) as u32 * thumb.width() / 64;
                    let sy = (2 * (i / SIDE * 4 + y) + 1) as u32 * thumb.height() / 64;
                    let pixel = thumb.get_pixel(sx, sy).0;
                    let alpha = pixel[3] as f32 / 255.;
                    let mut sample = [0.; 4];
                    for k in 0..3 {
                        sample[k] = pixel[k] as f32 / 255. * alpha + 0.5 * (1. - alpha);
                        p[k] += sample[k] / 16.;
                    }
                    square += light(&sample).powi(2) / 16.;
                }
            }
            p[3] = (square - light(p).powi(2)).max(0.).sqrt() * 2.;
        }
        let mut luminance = grid.map(|p| light(&p));
        let mean = luminance.iter().sum::<f32>() / N as f32;
        let scale = (luminance.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / N as f32)
            .sqrt()
            .max(0.08);
        for v in &mut luminance {
            *v = (*v - mean) / scale
        }
        Self {
            grid,
            words: [0.; WORDS],
            luminance,
        }
    }
    fn score(&self, other: &Self, mode: Mode) -> u8 {
        let overlap = self
            .words
            .iter()
            .zip(other.words)
            .map(|(a, b)| a.min(b))
            .sum::<f32>()
            .clamp(0., 1.);
        let mut best = 0.0_f32;
        // Compare all quarter turns and their reflections. Do not modify thumbnails.
        for flip in [false, true] {
            for turn in 0..4 {
                let mut color = 0.;
                let mut shape = 0.;
                for i in 0..N {
                    let x = i % SIDE;
                    let y = i / SIDE;
                    let x = if flip { SIDE - 1 - x } else { x };
                    let j = match turn {
                        0 => y * SIDE + x,
                        1 => x * SIDE + SIDE - 1 - y,
                        2 => N - 1 - (y * SIDE + x),
                        _ => (SIDE - 1 - x) * SIDE + y,
                    };
                    color += dist(&self.grid[i], &other.grid[j]);
                    shape += (self.luminance[i] - other.luminance[j]).abs()
                        + (self.grid[i][3] - other.grid[j][3]).abs();
                }
                let appearance = (-2.4 * (color / N as f32).sqrt()).exp();
                let layout = (-1.6 * shape / N as f32).exp();
                best = best.max(match mode {
                    Mode::Balanced => 0.40 * appearance + 0.35 * overlap + 0.25 * layout,
                    Mode::Color => 0.80 * overlap + 0.20 * appearance,
                    Mode::Layout => 0.85 * layout + 0.15 * appearance,
                });
            }
        }
        (best * 100.).round() as u8
    }
}

fn nearest(p: &Patch, centers: &[Patch]) -> (usize, f32) {
    let mut best = (0, f32::INFINITY);
    for (i, c) in centers.iter().enumerate() {
        let d = dist(p, c);
        if d < best.1 {
            best = (i, d)
        }
    }
    best
}

#[derive(Default)]
pub struct Index(pub Vec<Option<Photo>>);
impl Index {
    pub fn train(&mut self, control: &Control) -> Option<()> {
        // Deterministic farthest-first seeds and a bounded, evenly spaced training sample.
        let count = self.0.iter().flatten().count() * N;
        if count == 0 {
            return Some(());
        }
        // An odd stride visits all 64 patch positions instead of sampling
        // the same columns in every image when the folder is large.
        let stride = count.div_ceil(2048) | 1;
        let patches: Vec<_> = self
            .0
            .iter()
            .flatten()
            .flat_map(|p| p.grid.iter().copied())
            .step_by(stride)
            .collect();
        let mut centers = vec![patches[0]];
        let mut errors = vec![f32::INFINITY; patches.len()];
        while centers.len() < WORDS {
            if control.cancelled() {
                return None;
            }
            let mut far = (0, 0.);
            for (i, p) in patches.iter().enumerate() {
                errors[i] = errors[i].min(dist(p, centers.last().unwrap()));
                if errors[i] > far.1 {
                    far = (i, errors[i]);
                }
            }
            if far.1 < 0.001 {
                break;
            }
            centers.push(patches[far.0]);
        }
        for _ in 0..6 {
            if control.cancelled() {
                return None;
            }
            let mut sums = [[0.; 4]; WORDS];
            let mut counts = [0usize; WORDS];
            for p in &patches {
                let (k, _) = nearest(p, &centers);
                counts[k] += 1;
                for (sum, v) in sums[k].iter_mut().zip(p) {
                    *sum += v
                }
            }
            for (k, c) in centers.iter_mut().enumerate() {
                if counts[k] > 0 {
                    *c = sums[k].map(|v| v / counts[k] as f32)
                }
            }
        }
        for photo in self.0.iter_mut().flatten() {
            if control.cancelled() {
                return None;
            }
            photo.words.fill(0.);
            for p in &photo.grid {
                // Soft assignments avoid sharp score changes near cluster boundaries.
                let mut weights = [0.; WORDS];
                let mut total = 0.;
                for (i, c) in centers.iter().enumerate() {
                    let w = (-32. * dist(p, c)).exp();
                    weights[i] = w;
                    total += w;
                }
                if total < f32::MIN_POSITIVE {
                    photo.words[nearest(p, &centers).0] += 1. / N as f32;
                } else {
                    for (value, w) in photo.words.iter_mut().zip(weights) {
                        *value += w / total / N as f32
                    }
                }
            }
        }
        Some(())
    }
    pub fn scores(&self, id: usize, mode: Mode) -> Vec<Option<u8>> {
        let Some(Some(query)) = self.0.get(id) else {
            return vec![];
        };
        self.0
            .iter()
            .enumerate()
            .map(|(i, p)| p.as_ref().filter(|_| i != id).map(|p| query.score(p, mode)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::{Control, Index, Mode, Photo};
    use image::{Rgba, RgbaImage, imageops};
    #[test]
    fn palette_and_layout_prioritize_different_photos() {
        let pattern = |vertical: bool, red: bool| {
            RgbaImage::from_fn(32, 32, |x, y| {
                let bright = if vertical {
                    x < 16
                } else {
                    (x < 16) == (y < 16)
                };
                let value = if bright { 255 } else { 0 };
                if red {
                    Rgba([value, 0, 0, 255])
                } else {
                    Rgba([0, value, 0, 255])
                }
            })
        };
        let photos = [
            pattern(true, true),
            pattern(false, true),
            pattern(true, false),
        ];
        let mut index = Index(photos.iter().map(|p| Some(Photo::new(p))).collect());
        index.train(&Control::default()).unwrap();
        let color = index.scores(0, Mode::Color);
        let layout = index.scores(0, Mode::Layout);
        assert!(color[1] > color[2]);
        assert!(layout[2] > layout[1]);
    }
    #[test]
    fn rotated_and_resized_rank_above_unrelated() {
        let a = RgbaImage::from_fn(64, 64, |x, y| {
            if x < 16 && y < 48 {
                Rgba([220, 80, 0, 255])
            } else {
                Rgba([0, 10, 10, 255])
            }
        });
        let rotated = imageops::rotate90(&a);
        let small = imageops::resize(&a, 32, 32, imageops::FilterType::Triangle);
        let blue = RgbaImage::from_pixel(40, 40, Rgba([0, 0, 255, 255]));
        let mut index = Index(
            [&a, &rotated, &small, &blue]
                .into_iter()
                .map(|p| Some(Photo::new(p)))
                .collect(),
        );
        index.0.push(None);
        index.train(&Control::default()).unwrap();
        for mode in [Mode::Balanced, Mode::Color, Mode::Layout] {
            let s = index.scores(0, mode);
            assert_eq!(s[0], None);
            assert_eq!(s[1], Some(100));
            assert!(s[2] > s[3]);
            assert_eq!(s[4], None);
        }
        assert!(index.scores(4, Mode::Balanced).is_empty());
        let c = Control::default();
        c.cancel();
        assert!(index.train(&c).is_none());
    }
}
