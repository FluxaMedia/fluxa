use crate::gfx::{FontData, FontDefinitions, FontFamily, FontId};

const REGULAR: &str = "archivo-regular";
const MEDIUM: &str = "archivo-medium";
const SEMIBOLD: &str = "archivo-semibold";
const BOLD: &str = "archivo-bold";

pub fn regular(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(REGULAR.into()))
}

pub fn medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(MEDIUM.into()))
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(BOLD.into()))
}

static EPOCH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub(crate) fn epoch() -> u64 {
    EPOCH.load(std::sync::atomic::Ordering::Relaxed)
}

pub struct Face {
    pub family: Option<&'static str>,
    pub weight: f32,
    pub data: Vec<u8>,
}

pub const FAMILY: &str = "Archivo";

pub fn faces() -> Vec<Face> {
    let custom = fluxa_theme::user::active_fonts();
    let mut faces = Vec::new();
    for (weight_name, weight, bytes) in [
        (
            "regular",
            400.0,
            &include_bytes!("../../../../apps/android/app/src/main/res/font/archivo_regular.ttf")[..],
        ),
        (
            "medium",
            500.0,
            &include_bytes!("../../../../apps/android/app/src/main/res/font/archivo_medium.ttf")[..],
        ),
        (
            "semibold",
            600.0,
            &include_bytes!("../../../../apps/android/app/src/main/res/font/archivo_semibold.ttf")
                [..],
        ),
        (
            "bold",
            700.0,
            &include_bytes!("../../../../apps/android/app/src/main/res/font/archivo_bold.ttf")[..],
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
    faces
}

pub fn definitions() -> FontDefinitions {
    EPOCH.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert(
        SEMIBOLD.to_owned(),
        FontData::from_static(include_bytes!(
            "../../../../apps/android/app/src/main/res/font/archivo_semibold.ttf"
        ))
        .into(),
    );
    for (name, bytes) in [
        (
            MEDIUM,
            &include_bytes!("../../../../apps/android/app/src/main/res/font/archivo_medium.ttf")[..],
        ),
        (
            BOLD,
            &include_bytes!("../../../../apps/android/app/src/main/res/font/archivo_bold.ttf")[..],
        ),
    ] {
        fonts
            .font_data
            .insert(name.to_owned(), FontData::from_static(bytes).into());
    }
    fonts.font_data.insert(
        REGULAR.to_owned(),
        FontData::from_static(include_bytes!(
            "../../../../apps/android/app/src/main/res/font/archivo_regular.ttf"
        ))
        .into(),
    );
    let custom = fluxa_theme::user::active_fonts();
    for (weight, bytes) in &custom {
        let name = match *weight {
            "regular" => REGULAR,
            "medium" => MEDIUM,
            "bold" => BOLD,
            _ => SEMIBOLD,
        };
        fonts
            .font_data
            .insert(name.to_owned(), FontData::from_owned(bytes.to_vec()).into());
    }
    if let Some((_, bytes)) = custom.iter().find(|(weight, _)| *weight == "medium")
        && !custom.iter().any(|(weight, _)| *weight == "semibold")
    {
        fonts.font_data.insert(
            SEMIBOLD.to_owned(),
            FontData::from_owned(bytes.to_vec()).into(),
        );
    }
    let mut scripts = Vec::new();
    for (weight, arabic, hebrew) in [
        (
            "regular",
            &include_bytes!("../../fonts/noto_sans_arabic_regular.ttf")[..],
            &include_bytes!("../../fonts/noto_sans_hebrew_regular.ttf")[..],
        ),
        (
            "medium",
            &include_bytes!("../../fonts/noto_sans_arabic_medium.ttf")[..],
            &include_bytes!("../../fonts/noto_sans_hebrew_medium.ttf")[..],
        ),
        (
            "bold",
            &include_bytes!("../../fonts/noto_sans_arabic_bold.ttf")[..],
            &include_bytes!("../../fonts/noto_sans_hebrew_bold.ttf")[..],
        ),
    ] {
        let arabic_name = format!("noto-arabic-{weight}");
        let hebrew_name = format!("noto-hebrew-{weight}");
        fonts
            .font_data
            .insert(arabic_name.clone(), FontData::from_static(arabic).into());
        fonts
            .font_data
            .insert(hebrew_name.clone(), FontData::from_static(hebrew).into());
        scripts.push((weight, [arabic_name, hebrew_name]));
    }
    let script_fonts = |weight: &str| -> Vec<String> {
        scripts
            .iter()
            .find(|(name, _)| *name == weight)
            .map(|(_, names)| names.to_vec())
            .unwrap_or_default()
    };
    let fallbacks = fonts.families[&FontFamily::Proportional].clone();
    let proportional = fonts.families.get_mut(&FontFamily::Proportional).unwrap();
    proportional.insert(0, SEMIBOLD.to_owned());
    for (offset, name) in script_fonts("medium").into_iter().enumerate() {
        proportional.insert(1 + offset, name);
    }
    for (name, first, weight) in [
        ("archivo", SEMIBOLD, "medium"),
        (REGULAR, REGULAR, "regular"),
        (MEDIUM, MEDIUM, "medium"),
        (BOLD, BOLD, "bold"),
    ] {
        let mut family = vec![first.to_owned()];
        family.extend(script_fonts(weight));
        family.extend(fallbacks.iter().cloned());
        fonts.families.insert(FontFamily::Name(name.into()), family);
    }
    add_system_fallbacks(&mut fonts);
    fonts.font_data.insert(
        "noto-math".to_owned(),
        FontData::from_static(include_bytes!("../../fonts/noto_sans_math_regular.ttf")).into(),
    );
    for family in fonts.families.values_mut() {
        family.push("noto-math".to_owned());
    }
    fonts
}

#[cfg(target_os = "android")]
fn add_system_fallbacks(fonts: &mut FontDefinitions) {
    const FILES: &[&str] = &[
        "NotoSansCJK-Regular.ttc",
        "SECCJK-Regular.ttc",
        "NotoSansThai-Regular.ttf",
        "NotoSansDevanagari-VF.ttf",
        "NotoSansBengali-VF.ttf",
        "NotoSansTamil-VF.ttf",
        "NotoSansTelugu-VF.ttf",
        "NotoSansKannada-VF.ttf",
        "NotoSansMalayalam-VF.ttf",
        "NotoSansGujarati-Regular.ttf",
        "NotoSansGurmukhi-VF.ttf",
        "NotoSansGeorgian-VF.ttf",
        "NotoSansArmenian-VF.ttf",
        "NotoSansKhmer-VF.ttf",
        "NotoSansLao-Regular.ttf",
        "NotoSansMyanmar-Regular.ttf",
        "NotoSansSinhala-VF.ttf",
        "NotoSansEthiopic-VF.ttf",
    ];
    static MAPPED: std::sync::OnceLock<Vec<(String, &'static [u8])>> = std::sync::OnceLock::new();
    let mapped = MAPPED.get_or_init(|| {
        let mut found = Vec::new();
        let mut has_cjk = false;
        for file in FILES {
            let cjk = file.contains("CJK");
            if cjk && has_cjk {
                continue;
            }
            let Ok(handle) = std::fs::File::open(format!("/system/fonts/{file}")) else {
                continue;
            };
            let Ok(map) = (unsafe { memmap2::Mmap::map(&handle) }) else {
                continue;
            };
            let bytes: &'static [u8] = Box::leak(Box::new(map));
            has_cjk |= cjk;
            found.push((format!("system-{file}"), bytes));
        }
        found
    });
    for (name, bytes) in mapped {
        fonts
            .font_data
            .insert(name.clone(), FontData::from_static(bytes).into());
    }
    for family in fonts.families.values_mut() {
        family.extend(mapped.iter().map(|(name, _)| name.clone()));
    }
}

#[cfg(target_os = "linux")]
fn add_system_fallbacks(fonts: &mut FontDefinitions) {
    const FILES: &[&str] = &[
        "SamsungOneUI-400.ttf",
        "SamsungOneFallback-300.ttf",
        "SamsungOneUIJP-400.ttf",
        "SamsungOneUIKorean-400.ttf",
        "TizenTV_SCN-400.ttf",
        "TizenTV_TCN-400.ttf",
        "SamsungOneUIThai-450.ttf",
        "SamsungOneUIDevanagari-450.ttf",
        "SamsungOneUIBangla-450.ttf",
        "SamsungOneUITamil-400.ttf",
        "SamsungOneUITelugu-450.ttf",
        "SamsungOneUIKannada-400.ttf",
        "SamsungOneUIMalayalam-400.ttf",
        "SamsungOneUIGujarati-400.ttf",
        "SamsungOneUIGurmukhi-400.ttf",
        "SamsungOneUIGeorgian-400.ttf",
        "SamsungOneUIArmenian-400.ttf",
        "SamsungOneUIKhmer-450.ttf",
        "SamsungOneUILao-450.ttf",
        "SamsungOneUIMyanmar-450.ttf",
        "SamsungOneUISinhala-400.ttf",
        "SamsungOneUIEthiopic-400.ttf",
    ];
    static MAPPED: std::sync::OnceLock<Vec<(String, &'static [u8])>> = std::sync::OnceLock::new();
    let mapped = MAPPED.get_or_init(|| {
        let mut found = Vec::new();
        for file in FILES {
            let Ok(handle) = std::fs::File::open(format!("/usr/share/fonts/{file}")) else {
                continue;
            };
            let Ok(map) = (unsafe { memmap2::Mmap::map(&handle) }) else {
                continue;
            };
            let bytes: &'static [u8] = Box::leak(Box::new(map));
            found.push((format!("system-{file}"), bytes));
        }
        found
    });
    for (name, bytes) in mapped {
        fonts
            .font_data
            .insert(name.clone(), FontData::from_static(bytes).into());
    }
    for family in fonts.families.values_mut() {
        family.extend(mapped.iter().map(|(name, _)| name.clone()));
    }
}

#[cfg(not(any(target_os = "android", target_os = "linux")))]
fn add_system_fallbacks(_fonts: &mut FontDefinitions) {}
