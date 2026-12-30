#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ClickTarget {
    pub(crate) id: u64,
    pub(crate) rect: [f32; 4],
    pub(crate) label: String,
}

pub(crate) struct TextRun {
    pub(crate) text: String,
    pub(crate) rect: [f32; 4],
    pub(crate) size: f32,
}

