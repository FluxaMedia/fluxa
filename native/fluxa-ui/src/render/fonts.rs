pub struct Face {
    pub family: Option<&'static str>,
    pub weight: f32,
    pub data: Vec<u8>,
}

pub const FAMILY: &str = "Manrope";

pub fn faces() -> Vec<Face> {
    let custom = fluxa_theme::user::active_fonts();
    let mut faces = Vec::new();
    for (weight_name, weight, bytes) in [
        (
            "regular",
            400.0,
            &include_bytes!("../../fonts/manrope_regular.ttf")[..],
        ),
        (
            "medium",
            500.0,
            &include_bytes!("../../fonts/manrope_medium.ttf")[..],
        ),
        (
            "semibold",
            600.0,
            &include_bytes!("../../fonts/manrope_semibold.ttf")[..],
        ),
        (
            "bold",
            700.0,
            &include_bytes!("../../fonts/manrope_bold.ttf")[..],
        ),
    ] {
        let data = custom
            .iter()
            .find(|(name, _)| *name == weight_name)
            .map_or_else(|| bytes.to_vec(), |(_, bytes)| bytes.to_vec());
        faces.push(Face {
            family: Some(FAMILY),
            weight,
            data,
        });
    }
    #[cfg(not(target_arch = "wasm32"))]
    for bytes in [
        &include_bytes!("../../fonts/noto_sans_arabic_regular.ttf")[..],
        &include_bytes!("../../fonts/noto_sans_arabic_medium.ttf")[..],
        &include_bytes!("../../fonts/noto_sans_arabic_bold.ttf")[..],
        &include_bytes!("../../fonts/noto_sans_hebrew_regular.ttf")[..],
        &include_bytes!("../../fonts/noto_sans_hebrew_medium.ttf")[..],
        &include_bytes!("../../fonts/noto_sans_hebrew_bold.ttf")[..],
    ] {
        faces.push(Face {
            family: None,
            weight: 400.0,
            data: bytes.to_vec(),
        });
    }
    // Current Noto Color Emoji packages on Linux hold COLRv1 glyphs, which the text renderer cannot draw.
    #[cfg(any(windows, all(target_os = "linux", not(target_arch = "arm"))))]
    faces.push(Face {
        family: None,
        weight: 400.0,
        data: include_bytes!("../../fonts/twemoji_colr.ttf").to_vec(),
    });
    faces
}
