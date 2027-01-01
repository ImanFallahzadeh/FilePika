//! Offline object and face localization. No embeddings or person identity data.
use image::{DynamicImage, imageops::FilterType};
use rten::{Model, ModelOptions, op_registry};
use rten_tensor::{NdTensor, prelude::*};
use std::io;

const OBJECTS: &[u8] = include_bytes!("../../assets/lens/nanodet.onnx");
const FACES: &[u8] = include_bytes!("../../assets/lens/yunet.onnx");
pub const NOTICES: &str = concat!(
    "NanoDet • OpenCV Zoo • Apache-2.0\n",
    include_str!("../../assets/lens/nanodet-LICENSE.txt"),
    "\nYuNet • OpenCV Zoo\n",
    include_str!("../../assets/lens/yunet-LICENSE.txt")
);
const LABELS: [&str; 80] = [
    "person",
    "bicycle",
    "car",
    "motorcycle",
    "airplane",
    "bus",
    "train",
    "truck",
    "boat",
    "traffic light",
    "fire hydrant",
    "stop sign",
    "parking meter",
    "bench",
    "bird",
    "cat",
    "dog",
    "horse",
    "sheep",
    "cow",
    "elephant",
    "bear",
    "zebra",
    "giraffe",
    "backpack",
    "umbrella",
    "handbag",
    "tie",
    "suitcase",
    "frisbee",
    "skis",
    "snowboard",
    "sports ball",
    "kite",
    "baseball bat",
    "baseball glove",
    "skateboard",
    "surfboard",
    "tennis racket",
    "bottle",
    "wine glass",
    "cup",
    "fork",
    "knife",
    "spoon",
    "bowl",
    "banana",
    "apple",
    "sandwich",
    "orange",
    "broccoli",
    "carrot",
    "hot dog",
    "pizza",
    "donut",
    "cake",
    "chair",
    "couch",
    "potted plant",
    "bed",
    "dining table",
    "toilet",
    "TV",
    "laptop",
    "mouse",
    "remote",
    "keyboard",
    "cell phone",
    "microwave",
    "oven",
    "toaster",
    "sink",
    "refrigerator",
    "book",
    "clock",
    "vase",
    "scissors",
    "teddy bear",
    "hair dryer",
    "toothbrush",
];

#[derive(Clone, Debug)]
pub struct Hit {
    pub label: &'static str,
    pub score: f32,
    pub rect: [f32; 4], // x, y, width, height normalized to the oriented photo
}
impl Hit {
    fn iou(&self, b: &Self) -> f32 {
        let [x, y, w, h] = self.rect;
        let [a, b, c, d] = b.rect;
        let intersection =
            ((x + w).min(a + c) - x.max(a)).max(0.) * ((y + h).min(b + d) - y.max(b)).max(0.);
        intersection / (w * h + c * d - intersection)
    }
}
fn suppress(mut hits: Vec<Hit>) -> Vec<Hit> {
    hits.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut kept: Vec<Hit> = vec![];
    for h in hits {
        let threshold = if h.label == "face" { 0.3 } else { 0.55 };
        if !kept
            .iter()
            .any(|prev| prev.label == h.label && prev.iou(&h) > threshold)
        {
            kept.push(h);
        }
    }
    kept
}
struct Frame {
    width: f32,
    height: f32,
    left: f32,
    top: f32,
}
impl Frame {
    fn project(&self, label: &'static str, score: f32, rect: [f32; 4]) -> Option<Hit> {
        if !score.is_finite() || !rect.iter().all(|n| n.is_finite()) {
            return None;
        }
        let [l, t, r, b] = rect;
        let x = |v: f32| ((v - self.left) / self.width).clamp(0., 1.);
        let y = |v: f32| ((v - self.top) / self.height).clamp(0., 1.);
        let w = x(r) - x(l);
        let h = y(b) - y(t);
        (w > 0. && h > 0.).then_some(Hit {
            label,
            score,
            rect: [x(l), y(t), w, h],
        })
    }
}
fn run(model: &Model, image: &DynamicImage, faces: bool) -> io::Result<(Frame, Vec<Vec<f32>>)> {
    let n = if faces { 640 } else { 416 };
    let img = image.resize(n, n, FilterType::Triangle).to_rgb8();
    let (w, h) = img.dimensions();
    let (left, top) = ((n - w) / 2, (n - h) / 2);
    let frame = Frame {
        width: w as f32,
        height: h as f32,
        left: left as f32,
        top: top as f32,
    };
    let side = n as usize;
    let area = side * side;
    let mut input = vec![0.; 3 * area];
    for k in 0..3 {
        let (channel, mean, std) = if faces {
            (2 - k, 0., 1.)
        } else {
            (k, [103.53, 116.28, 123.675][k], [57.375, 57.12, 58.395][k])
        };
        let plane = &mut input[k * area..(k + 1) * area];
        plane.fill(-mean / std);
        for (x, y, rgb) in img.enumerate_pixels() {
            plane[((y + top) * n + x + left) as usize] = (rgb[channel] as f32 - mean) / std;
        }
    }
    let input = NdTensor::from_data([1, 3, side, side], input);
    // Request outputs by name. YuNet's landmark tensors aren't used.
    let names: &[&str] = if faces {
        &[
            "cls_8", "cls_16", "cls_32", "obj_8", "obj_16", "obj_32", "bbox_8", "bbox_16",
            "bbox_32",
        ]
    } else {
        &["792", "814", "836", "795", "817", "839"]
    };
    let outputs = names
        .iter()
        .map(|n| {
            model
                .find_node(n)
                .ok_or_else(|| io::Error::other("Missing detector output"))
        })
        .collect::<io::Result<Vec<_>>>()?;
    let values = model
        .run(vec![(model.input_ids()[0], input.into())], &outputs, None)
        .map_err(io::Error::other)?;
    let mut result = vec![];
    for (i, v) in values.into_iter().enumerate() {
        let tensor = v
            .into_tensor::<f32>()
            .ok_or_else(|| io::Error::other("Invalid detector tensor"))?;
        let channels = if faces {
            [1, 1, 4][i / 3]
        } else {
            [80, 32][i / 3]
        };
        if tensor.len() != (side / (8 << (i % 3))).pow(2) * channels {
            return Err(io::Error::other("Invalid detector dimensions"));
        }
        result.push(tensor.to_vec());
    }
    Ok((frame, result))
}

fn distance(bins: &[f32]) -> f32 {
    let max = bins.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let mut sum = 0.;
    let mut weighted = 0.;
    for (i, &logit) in bins.iter().enumerate() {
        let weight = (logit - max).exp();
        sum += weight;
        weighted += i as f32 * weight;
    }
    weighted / sum
}
pub struct Detectors {
    objects: Model,
    faces: Model,
}
impl Detectors {
    pub fn load() -> io::Result<Self> {
        let load = |bytes: &'static [u8]| {
            ModelOptions::with_ops(op_registry!(
                Conv, LeakyRelu, Add, Transpose, Split, Reshape, Sigmoid, Concat, Resize, MaxPool,
                Relu
            ))
            .load_static_slice(bytes)
            .map_err(io::Error::other)
        };
        Ok(Self {
            objects: load(OBJECTS)?,
            faces: load(FACES)?,
        })
    }
    pub fn detect(&self, img: &DynamicImage) -> io::Result<Vec<Hit>> {
        let mut hits = vec![];
        let (frame, values) = run(&self.objects, img, false)?;
        for (k, stride) in [8, 16, 32].into_iter().enumerate() {
            let cols = 416 / stride;
            let s = stride as f32;
            for (i, scores) in values[k].chunks_exact(80).enumerate() {
                let Some((class, &score)) =
                    scores.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1))
                else {
                    continue;
                };
                if score < 0.35 {
                    continue;
                }
                let x = (i % cols) as f32 * s + 0.5 * (s - 1.);
                let y = (i / cols) as f32 * s + 0.5 * (s - 1.);
                let offsets = &values[k + 3][i * 32..][..32];
                let [l, t, r, b] =
                    [0, 8, 16, 24].map(|offset| distance(&offsets[offset..offset + 8]) * s);
                hits.extend(frame.project(LABELS[class], score, [x - l, y - t, x + r, y + b]));
            }
        }
        let (frame, values) = run(&self.faces, img, true)?;
        for (k, stride) in [8, 16, 32].into_iter().enumerate() {
            let cols = 640 / stride;
            let s = stride as f32;
            for (i, &cls) in values[k].iter().enumerate() {
                let score = (cls.clamp(0., 1.) * values[k + 3][i].clamp(0., 1.)).sqrt();
                if score < 0.80 {
                    continue;
                }
                let offsets = &values[k + 6][i * 4..][..4];
                let x = ((i % cols) as f32 + offsets[0]) * s;
                let y = ((i / cols) as f32 + offsets[1]) * s;
                let w = offsets[2].exp() * s * 0.5;
                let h = offsets[3].exp() * s * 0.5;
                hits.extend(frame.project("face", score, [x - w, y - h, x + w, y + h]));
            }
        }
        Ok(suppress(hits))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bundled_detectors_find_person_and_face() {
        let img =
            image::load_from_memory(include_bytes!("../../tests/fixtures/astronaut.png")).unwrap();
        let hits = Detectors::load().unwrap().detect(&img).unwrap();
        assert!(hits.iter().any(|h| h.label == "person"), "{hits:?}");
        let faces: Vec<_> = hits.iter().filter(|h| h.label == "face").collect();
        assert_eq!(faces.len(), 1, "{hits:?}");
        let [x, y, w, h] = faces[0].rect;
        assert!(
            x < 0.44 && x + w > 0.44 && y < 0.22 && y + h > 0.22,
            "{hits:?}"
        );
    }
}
