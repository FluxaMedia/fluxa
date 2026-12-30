use crate::VoiceActivity;

pub(crate) const RATE: u32 = 16_000;
const FRAME: usize = 256;

pub(crate) fn detect(start: f64, speed: f64, samples: &[i16]) -> VoiceActivity {
    let mut detector = earshot::Detector::default();
    VoiceActivity {
        start,
        frame_seconds: FRAME as f64 / f64::from(RATE) * speed,
        probabilities: samples
            .chunks_exact(FRAME)
            .map(|frame| f64::from(detector.predict(frame).as_f32()))
            .collect(),
    }
}

pub(crate) fn timed_text(lines: &[(f64, f64, String)]) -> String {
    lines
        .iter()
        .map(|(start, end, text)| {
            let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
            format!("{start:.3} --> {end:.3}\n{text}\n\n")
        })
        .collect()
}
