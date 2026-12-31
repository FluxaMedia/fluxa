use image::RgbaImage;
use std::sync::{
    OnceLock,
    atomic::{AtomicBool, Ordering},
};

const MIN_WIDTH: u32 = 800;
const MIN_ASPECT: f32 = 1.4;
const SCAN_WIDTH: u32 = 480;

static WANTED: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Face {
    pub left: f32,
    pub right: f32,
}

pub fn look_for_faces(wanted: bool) {
    WANTED.store(wanted, Ordering::Relaxed);
}

fn model() -> Option<rustface::Model> {
    static MODEL: OnceLock<Option<rustface::Model>> = OnceLock::new();
    MODEL
        .get_or_init(|| {
            let bytes: &[u8] = include_bytes!("../data/seeta_fd_frontal_v1.0.bin");
            rustface::read_model(bytes).ok()
        })
        .clone()
}

pub(super) fn faces(image: &RgbaImage) -> Vec<Face> {
    let (width, height) = image.dimensions();
    if !WANTED.load(Ordering::Relaxed)
        || width < MIN_WIDTH
        || (width as f32) < height as f32 * MIN_ASPECT
    {
        return Vec::new();
    }
    scan(image)
}

pub(super) fn scan(image: &RgbaImage) -> Vec<Face> {
    let Some(model) = model() else {
        return Vec::new();
    };
    let (width, height) = image.dimensions();
    let rows = (SCAN_WIDTH * height / width.max(1)).max(1);
    let small = image::imageops::thumbnail(image, SCAN_WIDTH, rows);
    let gray = image::imageops::grayscale(&small);
    let mut detector = rustface::create_detector_with_model(model);
    detector.set_min_face_size(20);
    detector.set_score_thresh(2.0);
    detector.set_pyramid_scale_factor(0.8);
    detector.set_slide_window_step(4, 4);
    detector
        .detect(&rustface::ImageData::new(&gray, SCAN_WIDTH, rows))
        .iter()
        .map(|found| {
            let bounds = found.bbox();
            let left = bounds.x() as f32 / SCAN_WIDTH as f32;
            Face {
                left: left.max(0.0),
                right: (left + bounds.width() as f32 / SCAN_WIDTH as f32).min(1.0),
            }
        })
        .collect()
}

pub(super) fn center_on(faces: &[Face], visible: f32) -> Option<f32> {
    let group = |first: &Face| {
        let mut area = 0.0;
        let mut end = first.right;
        for face in faces.iter().filter(|face| {
            *face == first || (face.left >= first.left && face.right - first.left <= visible)
        }) {
            area += (face.right - face.left).powi(2);
            end = end.max(face.right);
        }
        (area, (first.left + end) * 0.5)
    };
    faces
        .iter()
        .map(group)
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, center)| center)
}
