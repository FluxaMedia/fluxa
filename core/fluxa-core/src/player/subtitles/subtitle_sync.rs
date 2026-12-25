use super::align::{Alignment, Segment, align};
use super::voice::{Lock, Voice, Window};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Interval {
    pub(crate) start: f64,
    pub(crate) end: f64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SubtitleCueRequest {
    subtitle_text: String,
    current_time: f64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SubtitleCueListRequest {
    subtitle_text: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SubtitleSyncApplyRequest {
    captured_time: f64,
    cue_start: f64,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub(crate) struct SubtitleCue {
    pub(crate) start: f64,
    pub(crate) end: f64,
    pub(crate) text: String,
}

pub(crate) fn subtitle_cue_list_json(request_json: &str) -> Option<String> {
    let request = serde_json::from_str::<SubtitleCueListRequest>(request_json).ok()?;
    let cues = parse_subtitle_cues_with_text(&request.subtitle_text)
        .into_iter()
        .map(|cue| json!({ "start": cue.start, "end": cue.end, "text": cue.text }))
        .collect::<Vec<_>>();
    Some(json!({ "cues": cues }).to_string())
}

pub(crate) fn subtitle_sync_capture_json(request_json: &str) -> Option<String> {
    let request = serde_json::from_str::<SubtitleCueRequest>(request_json).ok()?;
    if !request.current_time.is_finite() {
        return None;
    }
    let cues = parse_subtitle_cues_with_text(&request.subtitle_text)
        .into_iter()
        .map(|cue| json!({ "start": cue.start, "end": cue.end, "text": cue.text }))
        .collect::<Vec<_>>();
    Some(json!({ "capturedTime": request.current_time, "cues": cues }).to_string())
}

pub(crate) fn subtitle_sync_apply_json(request_json: &str) -> Option<String> {
    let request = serde_json::from_str::<SubtitleSyncApplyRequest>(request_json).ok()?;
    let delay = delay_for_cue(request.captured_time, request.cue_start)?;
    Some(
        json!({
            "delaySeconds": delay,
            "capturedTime": request.captured_time,
            "cueStart": request.cue_start
        })
        .to_string(),
    )
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SubtitleSyncEstimateRequest {
    subtitle_text: String,
    #[serde(default)]
    reference_text: Option<String>,
    #[serde(default)]
    windows: Vec<AudioWindow>,
    #[serde(default)]
    bridges: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AudioWindow {
    start: f64,
    frame_seconds: f64,
    probabilities: Vec<f64>,
}

fn locked(lock: Lock) -> Alignment {
    Alignment {
        delay_seconds: lock.delay,
        scale: lock.scale,
        confidence: lock.margin / (lock.margin + 1.0),
        matched: 0,
        segments: vec![Segment {
            from: 0.0,
            delay: lock.delay,
        }],
    }
}

fn anchored(subtitle: &str, anchor: &str, lock: Lock) -> Option<Alignment> {
    let mut cues = parse_subtitle_cues_with_text(anchor);
    if lock.scale != 1.0 || lock.delay != 0.0 {
        cues = retime(&cues, &locked(lock));
    }
    align(spoken_intervals(subtitle), spoken(&cues))
}

fn by_voice(subtitle: &str, others: &[&str], voice: &Voice) -> Option<Alignment> {
    let own = voice.lock(&spoken_intervals(subtitle));
    let anchor = others
        .iter()
        .filter_map(|text| Some((*text, voice.lock(&spoken_intervals(text))?)))
        .max_by(|a, b| a.1.margin.total_cmp(&b.1.margin));
    match (anchor, own) {
        (Some((text, lock)), own) if own.is_none_or(|own| lock.margin >= own.margin) => {
            anchored(subtitle, text, lock).or_else(|| own.map(locked))
        }
        (anchor, Some(own)) => anchor
            .and_then(|(text, lock)| anchored(subtitle, text, lock))
            .filter(|found| found.segments.len() > 1)
            .or_else(|| Some(locked(own))),
        _ => None,
    }
}

pub(crate) fn subtitle_sync_estimate_json(request_json: &str) -> Option<String> {
    let request = serde_json::from_str::<SubtitleSyncEstimateRequest>(request_json).ok()?;
    let subtitle = request.subtitle_text.as_str();
    let embedded = request
        .reference_text
        .as_deref()
        .filter(|text| !text.trim().is_empty());
    let windows = request
        .windows
        .into_iter()
        .map(|window| Window {
            start: window.start,
            frame_seconds: window.frame_seconds,
            probabilities: window.probabilities,
        })
        .collect::<Vec<_>>();
    let heard = Voice::new(&windows).and_then(|voice| {
        let others = embedded
            .into_iter()
            .chain(request.bridges.iter().map(String::as_str))
            .collect::<Vec<_>>();
        by_voice(subtitle, &others, &voice)
    });
    let alignment =
        heard.or_else(|| align(spoken_intervals(subtitle), spoken_intervals(embedded?)))?;
    Some(
        json!({
            "delaySeconds": alignment.delay_seconds,
            "scale": alignment.scale,
            "confidence": alignment.confidence,
            "matched": alignment.matched,
            "segments": alignment.segments
        })
        .to_string(),
    )
}

pub(crate) fn delay_for_cue(captured_time: f64, cue_start: f64) -> Option<f64> {
    if !captured_time.is_finite() || !cue_start.is_finite() {
        return None;
    }
    let delay = (captured_time - cue_start).clamp(-10_000.0, 10_000.0);
    Some((delay * 10.0).round() / 10.0)
}

pub(crate) fn speech_intervals_from_energy(frame_seconds: f64, energies: &[f64]) -> Vec<Interval> {
    if !(frame_seconds.is_finite() && frame_seconds > 0.0) || energies.len() < 10 {
        return Vec::new();
    }
    let db = energies
        .iter()
        .map(|rms| 20.0 * rms.max(1e-6).log10())
        .collect::<Vec<_>>();
    let mut sorted = db.clone();
    sorted.sort_by(f64::total_cmp);
    let percentile = |p: f64| sorted[((sorted.len() - 1) as f64 * p) as usize];
    let floor = percentile(0.2);
    let ceiling = percentile(0.95);
    if ceiling - floor < 6.0 {
        return Vec::new();
    }
    let threshold = floor + (ceiling - floor) * 0.35;

    let min_frames = (0.3 / frame_seconds).ceil() as usize;
    let max_gap = (0.4 / frame_seconds).ceil() as usize;
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for (index, value) in db.iter().enumerate() {
        if *value < threshold {
            continue;
        }
        match runs.last_mut() {
            Some(last) if index - last.1 <= max_gap => last.1 = index + 1,
            _ => runs.push((index, index + 1)),
        }
    }
    runs.into_iter()
        .filter(|(start, end)| end - start >= min_frames)
        .map(|(start, end)| Interval {
            start: start as f64 * frame_seconds,
            end: end as f64 * frame_seconds,
        })
        .collect()
}

pub(crate) fn intervals_from_text(text: &str) -> Vec<Interval> {
    spoken_intervals(text)
}

pub(crate) fn align_subtitle_text(
    subtitle_text: &str,
    reference: Vec<Interval>,
) -> Option<Alignment> {
    align(spoken_intervals(subtitle_text), reference)
}

pub(crate) fn retime(cues: &[SubtitleCue], alignment: &Alignment) -> Vec<SubtitleCue> {
    cues.iter()
        .map(|cue| {
            let delay = alignment
                .segments
                .iter()
                .rev()
                .find(|segment| segment.from <= cue.start)
                .map_or(alignment.delay_seconds, |segment| segment.delay);
            SubtitleCue {
                start: cue.start * alignment.scale + delay,
                end: cue.end * alignment.scale + delay,
                text: cue.text.clone(),
            }
        })
        .collect()
}

const SHORTEST_LINE: f64 = 0.3;
const LONGEST_LINE: f64 = 12.0;

fn spoken(cues: &[SubtitleCue]) -> Vec<Interval> {
    let mut lines = cues
        .iter()
        .filter(|cue| {
            let text = cue.text.trim();
            let wrapped = |open: char, close: char| text.starts_with(open) && text.ends_with(close);
            (SHORTEST_LINE..=LONGEST_LINE).contains(&(cue.end - cue.start))
                && !(wrapped('[', ']') || wrapped('(', ')') || text.contains('♪'))
        })
        .map(|cue| Interval {
            start: cue.start,
            end: cue.end,
        })
        .collect::<Vec<_>>();
    lines.sort_by(|a, b| a.start.total_cmp(&b.start));
    lines.dedup_by(|next, kept| next.start - kept.start < 0.1);
    lines
}

fn spoken_intervals(text: &str) -> Vec<Interval> {
    spoken(&parse_subtitle_cues_with_text(text))
}

#[expect(
    clippy::expect_used,
    reason = "static literal regex is not input-dependent"
)]
fn subtitle_tag_regex() -> &'static Regex {
    static VALUE: OnceLock<Regex> = OnceLock::new();
    VALUE.get_or_init(|| Regex::new(r"<[^>]+>").expect("valid subtitle tag regex"))
}

#[expect(
    clippy::expect_used,
    reason = "static literal regex is not input-dependent"
)]
fn timed_text_regex() -> &'static Regex {
    static VALUE: OnceLock<Regex> = OnceLock::new();
    VALUE
        .get_or_init(|| Regex::new(r#"(?s)<p\b([^>]*)>(.*?)</p>"#).expect("valid timed text regex"))
}

#[expect(
    clippy::expect_used,
    reason = "static literal regex is not input-dependent"
)]
fn timed_text_attribute_regex() -> &'static Regex {
    static VALUE: OnceLock<Regex> = OnceLock::new();
    VALUE.get_or_init(|| {
        Regex::new(r#"\b([td])=['\"](\d+)['\"]"#).expect("valid timed text attribute regex")
    })
}

fn timed_text_boundary_regex() -> &'static Regex {
    static VALUE: OnceLock<Regex> = OnceLock::new();
    VALUE.get_or_init(|| {
        Regex::new(r#"\b(begin|end)=['\"]([^'\"]+)['\"]"#).expect("valid timed text boundary regex")
    })
}

fn decode_subtitle_text(value: &str) -> String {
    subtitle_tag_regex()
        .replace_all(value, "")
        .replace("&amp;", "&")
        .replace("&nbsp;", " ")
        .replace("&#160;", " ")
        .replace("&#xA0;", " ")
        .replace("&#xa0;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .trim()
        .to_string()
}

fn parse_timed_text_cues(text: &str) -> Vec<SubtitleCue> {
    timed_text_regex()
        .captures_iter(text)
        .filter_map(|capture| {
            let attributes = capture.get(1)?.as_str();
            let attribute = |name: &str| {
                timed_text_attribute_regex()
                    .captures_iter(attributes)
                    .find_map(|item| {
                        (item.get(1)?.as_str() == name)
                            .then(|| item.get(2)?.as_str().parse::<f64>().ok())
                            .flatten()
                    })
            };
            let boundary = |name: &str| {
                timed_text_boundary_regex()
                    .captures_iter(attributes)
                    .find_map(|item| {
                        (item.get(1)?.as_str() == name)
                            .then(|| parse_timed_text_time(item.get(2)?.as_str()))
                            .flatten()
                    })
            };
            let start = attribute("t")
                .map(|value| value / 1000.0)
                .or_else(|| boundary("begin"))?;
            let end = attribute("d")
                .map(|value| start + value / 1000.0)
                .or_else(|| boundary("end"))?;
            let cue_text = decode_subtitle_text(capture.get(2)?.as_str());
            (!cue_text.is_empty()).then_some(SubtitleCue {
                start,
                end,
                text: cue_text,
            })
        })
        .collect()
}

fn parse_timed_text_time(value: &str) -> Option<f64> {
    let trimmed = value.trim();
    if let Some(seconds) = trimmed.strip_suffix('s') {
        return seconds.parse::<f64>().ok();
    }
    parse_timestamp(trimmed)
}

#[expect(
    clippy::indexing_slicing,
    reason = "line cursor is checked against the collected line count before each access"
)]
pub(crate) fn parse_subtitle_cues_with_text(text: &str) -> Vec<SubtitleCue> {
    let trimmed = text.trim_start();
    if trimmed.starts_with("<?xml") || trimmed.starts_with("<timedtext") {
        return parse_timed_text_cues(text);
    }
    let mut cues = Vec::new();
    let lines = text.lines().collect::<Vec<_>>();
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index].trim();
        if let Some(dialogue) = line.strip_prefix("Dialogue:") {
            let fields = dialogue.splitn(10, ',').collect::<Vec<_>>();
            if let (Some(start), Some(end), Some(text)) =
                (fields.get(1), fields.get(2), fields.get(9))
                && let (Some(start), Some(end)) =
                    (parse_timestamp(start.trim()), parse_timestamp(end.trim()))
                && end > start
            {
                cues.push(SubtitleCue {
                    start,
                    end,
                    text: text
                        .replace("\\N", " ")
                        .replace("{\\", "{")
                        .trim()
                        .to_string(),
                });
            }
            index += 1;
            continue;
        }
        if let Some((start, rest)) = line.split_once("-->") {
            let end = rest.split_whitespace().next().and_then(parse_timestamp);
            let start = parse_timestamp(start.trim());
            index += 1;
            let mut cue_text = Vec::new();
            while index < lines.len() && !lines[index].trim().is_empty() {
                cue_text.push(lines[index].trim());
                index += 1;
            }
            if let (Some(start), Some(end)) = (start, end)
                && end > start
            {
                cues.push(SubtitleCue {
                    start,
                    end,
                    text: decode_subtitle_text(&cue_text.join("\n")),
                });
            }
            continue;
        }
        index += 1;
    }
    cues
}

fn parse_timestamp(value: &str) -> Option<f64> {
    let normalized = value.replace(',', ".");
    let segments = normalized.split(':').collect::<Vec<_>>();
    let seconds = segments.last()?.parse::<f64>().ok()?;
    let minutes = segments
        .iter()
        .rev()
        .nth(1)
        .map(|value| value.parse::<f64>())
        .transpose()
        .ok()?
        .unwrap_or_default();
    let hours = segments
        .iter()
        .rev()
        .nth(2)
        .map(|value| value.parse::<f64>())
        .transpose()
        .ok()?
        .unwrap_or_default();
    Some(hours * 3600.0 + minutes * 60.0 + seconds)
}

#[cfg(test)]
mod tests {
    use super::{
        parse_subtitle_cues_with_text, speech_intervals_from_energy, subtitle_cue_list_json,
        subtitle_sync_apply_json, subtitle_sync_capture_json, subtitle_sync_estimate_json,
    };
    use serde_json::Value;

    #[test]
    fn energy_envelope_becomes_speech_intervals() {
        let mut energies = vec![0.002; 1000];
        for range in [100..160, 300..330, 302..310, 600..700, 650..652] {
            for i in range {
                energies[i] = 0.1;
            }
        }
        energies[330..334].fill(0.002);
        energies[500] = 0.1;
        let intervals = speech_intervals_from_energy(0.05, &energies);
        let starts = intervals.iter().map(|i| i.start).collect::<Vec<_>>();
        assert_eq!(starts, vec![5.0, 15.0, 30.0]);
        assert!((intervals[1].end - 16.5).abs() < 0.01);
    }

    #[test]
    fn flat_envelope_has_no_speech() {
        assert!(speech_intervals_from_energy(0.05, &[0.01; 500]).is_empty());
    }

    #[test]
    fn shared_parser_handles_short_vtt_and_timed_text() {
        let vtt = parse_subtitle_cues_with_text(
            "WEBVTT\n\n01.000 --> 02.500\n<b>Hello</b> &amp; world&nbsp;",
        );
        assert_eq!(vtt[0].start, 1.0);
        assert_eq!(vtt[0].text, "Hello & world");
        let timed =
            parse_subtitle_cues_with_text("<timedtext><p d='500' t='1000'>Hi</p></timedtext>");
        assert_eq!(timed[0].end, 1.5);
        let ttml = parse_subtitle_cues_with_text(
            "<?xml version='1.0'?><tt><body><p begin='00:00:02.000' end='2.75s'>Hi</p></body></tt>",
        );
        assert_eq!(ttml[0].start, 2.0);
        assert_eq!(ttml[0].end, 2.75);
    }

    #[test]
    fn exposes_all_cues_and_applies_clicked_cue_delay() {
        let captured = subtitle_sync_capture_json(r#"{
          "subtitleText":"1\n00:00:10,000 --> 00:00:11,000\nMerhaba\n\n2\n00:00:20,000 --> 00:00:21,000\nNasılsın?",
          "currentTime":11.6
        }"#).expect("capture");
        let captured: Value = serde_json::from_str(&captured).expect("valid capture");
        assert_eq!(captured["cues"].as_array().map(Vec::len), Some(2));
        assert_eq!(captured["cues"][0]["text"], "Merhaba");

        let applied = subtitle_sync_apply_json(&format!(
            r#"{{"capturedTime":{},"cueStart":{}}}"#,
            captured["capturedTime"], captured["cues"][0]["start"]
        ))
        .expect("apply");
        let applied: Value = serde_json::from_str(&applied).expect("valid apply");
        assert_eq!(applied["delaySeconds"], 1.6);
    }

    #[test]
    fn cue_list_is_available_without_a_playback_time() {
        let result =
            subtitle_cue_list_json(r#"{"subtitleText":"00:00:01,000 --> 00:00:02,000\nHello"}"#)
                .expect("cue list");
        let value: Value = serde_json::from_str(&result).expect("valid cue list");
        assert_eq!(value["cues"][0]["start"], 1.0);
    }

    #[test]
    fn estimate_finds_the_shift_against_a_reference_subtitle() {
        let cues = |shift: f64| {
            (0..40)
                .map(|n| {
                    let start = 10.0 + n as f64 * 7.3 + ((n * n) % 7) as f64 * 1.7 + shift;
                    let stamp = |t: f64| {
                        format!(
                            "{:02}:{:02}:{:02},{:03}",
                            (t / 3600.0) as u32,
                            (t / 60.0) as u32 % 60,
                            t as u32 % 60,
                            ((t.fract()) * 1000.0) as u32
                        )
                    };
                    format!(
                        "{}\n{} --> {}\nline {}\n",
                        n + 1,
                        stamp(start),
                        stamp(start + 2.0),
                        n
                    )
                })
                .collect::<Vec<_>>()
                .join("\n")
        };
        let request = serde_json::json!({
            "subtitleText": cues(4.0),
            "referenceText": cues(0.0),
        });
        let result = subtitle_sync_estimate_json(&request.to_string()).expect("estimate");
        let result: Value = serde_json::from_str(&result).expect("valid estimate");
        let delay = result["delaySeconds"].as_f64().expect("delay");
        assert!((delay + 4.0).abs() < 0.2, "delay was {delay}");
    }

    #[test]
    fn long_subtitle_against_a_short_reference_window() {
        let stamp = |t: f64| {
            format!(
                "{:02}:{:02}:{:02},{:03}",
                (t / 3600.0) as u32,
                (t / 60.0) as u32 % 60,
                t as u32 % 60,
                ((t.fract()) * 1000.0) as u32
            )
        };
        let cues = |shift: f64, from: f64, to: f64| {
            (0..900)
                .map(|n| 5.0 + n as f64 * 5.3 + ((n * 7919 + 13) % 97) as f64 * 0.07)
                .filter(|start| (from..to).contains(start))
                .enumerate()
                .map(|(n, start)| {
                    format!(
                        "{}\n{} --> {}\nline {}\n",
                        n + 1,
                        stamp(start + shift),
                        stamp(start + shift + 1.5),
                        n
                    )
                })
                .collect::<Vec<_>>()
                .join("\n")
        };
        let request = serde_json::json!({
            "subtitleText": cues(3.0, 0.0, 5000.0),
            "referenceText": cues(0.0, 600.0, 840.0),
        });
        let started = std::time::Instant::now();
        let result = subtitle_sync_estimate_json(&request.to_string()).expect("estimate");
        assert!(
            started.elapsed().as_secs() < 10,
            "took {:?}",
            started.elapsed()
        );
        let result: Value = serde_json::from_str(&result).expect("valid estimate");
        let delay = result["delaySeconds"].as_f64().expect("delay");
        assert!((delay + 3.0).abs() < 0.2, "delay was {delay}");
    }

    fn srt(times: impl Iterator<Item = f64>) -> String {
        times
            .enumerate()
            .map(|(n, start)| {
                let stamp = |t: f64| {
                    format!(
                        "{:02}:{:02}:{:06.3}",
                        (t / 3600.0) as u32,
                        (t / 60.0) as u32 % 60,
                        t % 60.0
                    )
                };
                format!("{n}\n{} --> {}\nline\n\n", stamp(start), stamp(start + 1.5))
            })
            .collect()
    }

    fn dialogue() -> impl Iterator<Item = f64> {
        (0..600_u64).scan(20.0, |time, n| {
            *time += 2.0 + ((n * 7919 + 13) % 97) as f64 * 0.06;
            Some(*time)
        })
    }

    fn estimate(subtitle: String, reference: String) -> Option<Value> {
        let request = serde_json::json!({
            "subtitleText": subtitle,
            "referenceText": reference,
        });
        subtitle_sync_estimate_json(&request.to_string())
            .and_then(|result| serde_json::from_str(&result).ok())
    }

    #[test]
    fn a_removed_break_gives_two_delays() {
        let half = dialogue().nth(300).expect("cue");
        let subtitle = srt(dialogue().map(|t| if t < half { t + 2.0 } else { t + 47.0 }));
        let result = estimate(subtitle, srt(dialogue())).expect("estimate");
        let delays = result["segments"]
            .as_array()
            .expect("segments")
            .iter()
            .filter_map(|segment| segment["delay"].as_f64())
            .collect::<Vec<_>>();
        assert_eq!(delays, vec![-2.0, -47.0]);
    }

    #[test]
    fn framerate_drift_is_undone() {
        let subtitle = srt(dialogue().map(|t| t * 25.0 / 23.976 + 5.0));
        let result = estimate(subtitle, srt(dialogue())).expect("estimate");
        let scale = result["scale"].as_f64().expect("scale");
        assert!((scale - 23.976 / 25.0).abs() < 0.001, "scale was {scale}");
    }

    #[test]
    fn unrelated_subtitle_is_refused() {
        let other = (0..600_u64).scan(31.0, |time, n| {
            *time += 1.7 + ((n * 6271 + 5) % 89) as f64 * 0.07;
            Some(*time)
        });
        assert!(estimate(srt(other), srt(dialogue())).is_none());
    }

    fn heard(subtitle: String, bridges: Vec<String>) -> Option<Value> {
        let mut probabilities = vec![0.05; 40_000];
        for start in dialogue() {
            let from = (start / 0.05) as usize;
            if let Some(frames) = probabilities.get_mut(from..from + 30) {
                frames.fill(0.95);
            }
        }
        let request = serde_json::json!({
            "subtitleText": subtitle,
            "windows": [{"start": 0.0, "frameSeconds": 0.05, "probabilities": probabilities}],
            "bridges": bridges,
        });
        subtitle_sync_estimate_json(&request.to_string())
            .and_then(|result| serde_json::from_str(&result).ok())
    }

    #[test]
    fn the_bridge_the_audio_agrees_with_wins() {
        let drifting = srt(dialogue()
            .enumerate()
            .map(|(n, t)| t + 3.0 + ((n * 37) % 11) as f64 * 0.3));
        let result = heard(
            srt(dialogue().map(|t| t - 8.0)),
            vec![drifting, srt(dialogue())],
        )
        .expect("estimate");
        assert_eq!(result["delaySeconds"], 8.0);
    }

    #[test]
    fn audio_without_a_clear_winner_changes_nothing() {
        let other = (0..600_u64).scan(31.0, |time, n| {
            *time += 1.7 + ((n * 6271 + 5) % 89) as f64 * 0.07;
            Some(*time)
        });
        assert!(heard(srt(other), Vec::new()).is_none());
    }

    #[test]
    fn a_translation_that_merges_and_shifts_lines_still_matches() {
        let translated = dialogue()
            .enumerate()
            .filter(|(n, _)| n % 4 != 0)
            .map(|(n, t)| t + 12.0 + ((n * 37) % 11) as f64 * 0.05 - 0.25);
        let result = estimate(srt(translated), srt(dialogue())).expect("estimate");
        let delay = result["delaySeconds"].as_f64().expect("delay");
        assert!((delay + 12.0).abs() <= 0.2, "delay was {delay}");
        assert_eq!(result["segments"].as_array().map(Vec::len), Some(1));
    }

    #[test]
    fn samples_that_disagree_about_the_delay_are_refused() {
        let half = dialogue().nth(300).expect("cue");
        let subtitle = srt(dialogue().map(|t| if t < half { t + 2.0 } else { t + 47.0 }));
        let sampled = [200.0, 800.0, 2000.0]
            .into_iter()
            .flat_map(|from| dialogue().filter(move |t| (from..from + 90.0).contains(t)));
        assert!(estimate(subtitle, srt(sampled)).is_none());
    }
}
