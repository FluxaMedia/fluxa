use std::time::Duration;

use fluxa_core::player::stream_badges::Playing;
use fluxa_ui::{StatsSection, localized};
use serde_json::Value;

pub(super) const REFRESH: Duration = Duration::from_millis(500);
pub(super) const SAMPLE: Duration = Duration::from_secs(2);
pub(super) const SELDOM: Duration = Duration::from_secs(300);

#[derive(Clone, Debug, Default)]
pub struct PlaybackStats {
    pub container: Option<String>,
    pub video_codec: Option<String>,
    pub hwdec: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub fps: Option<f64>,
    pub container_fps: Option<f64>,
    pub display_fps: Option<f64>,
    pub video_bitrate: Option<f64>,
    pub primaries: Option<String>,
    pub gamma: Option<String>,
    pub out_primaries: Option<String>,
    pub out_gamma: Option<String>,
    pub peak: Option<f64>,
    pub audio_codec: Option<String>,
    pub sample_rate: Option<u32>,
    pub channels: Option<String>,
    pub audio_bitrate: Option<f64>,
    pub video_decoder: Option<String>,
    pub audio: Option<Value>,
    pub cache_seconds: Option<f64>,
    pub cache_speed: Option<f64>,
    pub decoder_drops: Option<u64>,
    pub renderer_drops: Option<u64>,
    pub mistimed: Option<u64>,
    pub vo_delayed: Option<u64>,
    pub avsync: Option<f64>,
    pub dovi: Option<Value>,
    pub output_width: Option<u32>,
    pub output_height: Option<u32>,
    /// Only while the TV shows the video itself, on its own plane behind the window.
    pub tv_plane: Option<Value>,
    pub shaders: Option<bool>,
}

#[derive(Default)]
pub(super) struct Session {
    pub language: String,
    pub source: Option<String>,
    pub addon: Option<String>,
    pub anime4k: Option<String>,
    pub subtitles: Option<String>,
}

fn bitrate(bits: f64) -> String {
    if bits >= 1_000_000.0 {
        format!("{:.1} Mbps", bits / 1_000_000.0)
    } else {
        format!("{:.0} kbps", bits / 1000.0)
    }
}

fn speed(bytes: f64) -> String {
    bitrate(bytes * 8.0)
}

fn fps(value: f64) -> String {
    format!("{value:.2}")
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_owned()
}

fn colors(primaries: &Option<String>, gamma: &Option<String>, peak: Option<f64>) -> Option<String> {
    let range = gamma.as_deref().map(|gamma| match gamma {
        "pq" => "HDR (PQ)",
        "hlg" => "HDR (HLG)",
        _ => "SDR",
    });
    let mut parts: Vec<String> = range.map(str::to_owned).into_iter().collect();
    parts.extend(primaries.as_ref().map(|name| name.to_uppercase()));
    if parts.is_empty() {
        return None;
    }
    if let Some(peak) = peak.filter(|peak| *peak > 1.0) {
        parts.push(format!("{:.0} nits", peak * 203.0));
    }
    Some(parts.join(" · "))
}

fn codec_name(name: &str) -> String {
    let short = name.split([' ', '/', '(']).next().unwrap_or(name);
    match short.to_lowercase().as_str() {
        "h264" | "h.264" => "H.264".to_owned(),
        "hevc" | "h265" | "h.265" => "HEVC".to_owned(),
        "mpeg2video" => "MPEG-2".to_owned(),
        "ac3" => "Dolby Digital".to_owned(),
        "eac3" => "Dolby Digital Plus".to_owned(),
        "truehd" => "Dolby TrueHD".to_owned(),
        "dca" => "DTS".to_owned(),
        "vorbis" => "Vorbis".to_owned(),
        "opus" => "Opus".to_owned(),
        short if short.starts_with("pcm") => "PCM".to_owned(),
        short => short.to_uppercase(),
    }
}

fn container_name(formats: &str) -> String {
    let first = formats.split(',').next().unwrap_or(formats);
    match first {
        "mov" => "MP4".to_owned(),
        "matroska" => "MKV".to_owned(),
        "mpegts" => "MPEG-TS".to_owned(),
        other => other.to_uppercase(),
    }
}

fn section(title: &str, rows: Vec<(&'static str, Option<String>)>) -> Option<StatsSection> {
    let rows: Vec<(String, String)> = rows
        .into_iter()
        .filter_map(|(label, value)| Some((label.to_owned(), value?)))
        .collect();
    (!rows.is_empty()).then(|| StatsSection {
        title: title.to_owned(),
        rows,
    })
}

impl PlaybackStats {
    pub(super) fn playing(&self) -> Playing {
        let dovi = self.dovi.as_ref();
        Playing {
            width: self.width,
            video_codec: self.video_codec.clone(),
            gamma: self.gamma.clone(),
            dolby_vision: dovi.is_some_and(|map| map["profile"].as_i64().is_some_and(|p| p > 0)),
            hdr10_plus: self.tv_hdr10_plus()
                || dovi.is_some_and(|map| map["hdr10-plus"]["peak"].is_number()),
            audio_codec: self.audio_codec.clone(),
            audio_profile: self
                .audio
                .as_ref()
                .and_then(|audio| audio["source"]["profile"].as_str())
                .map(str::to_owned),
            channels: self.channels.clone(),
        }
    }

    fn tv_hdr10_plus(&self) -> bool {
        self.tv_plane
            .as_ref()
            .is_some_and(|plane| plane["hdr10-plus"].as_bool() == Some(true))
    }

    pub(super) fn drops(&self) -> u64 {
        self.decoder_drops.unwrap_or(0) + self.renderer_drops.unwrap_or(0)
    }

    fn rows(&self, session: &Session) -> Rows {
        let t = |key: &str| localized(key, &session.language);
        let size = self
            .width
            .zip(self.height)
            .map(|(width, height)| format!("{width}×{height}"));
        let frame_rate = self
            .container_fps
            .or(self.fps)
            .map(|rate| format!("{} fps", fps(rate)));
        let codec = self
            .video_decoder
            .as_ref()
            .or(self.video_codec.as_ref())
            .map(|name| codec_name(name));
        let decoder = self.video_codec.as_ref().map(|_| match &self.hwdec {
            Some(hardware) if hardware != "no" => {
                format!("{} · {hardware}", t("player.stats_hardware"))
            }
            _ => t("player.stats_software"),
        });
        let join = |parts: Vec<Option<String>>| {
            let parts: Vec<String> = parts.into_iter().flatten().collect();
            (!parts.is_empty()).then(|| parts.join(" · "))
        };
        let picture = join(vec![
            size,
            frame_rate,
            self.video_bitrate.filter(|b| *b > 0.0).map(bitrate),
        ]);
        let mut color_in = colors(&self.primaries, &self.gamma, self.peak);
        if self.tv_hdr10_plus() {
            color_in = color_in.map(|color| color.replacen("HDR (PQ)", "HDR10+", 1));
        }
        // mpv only draws the window above the TV's plane: its colors and size are not
        // those of the video.
        let on_tv_plane = self.tv_plane.is_some();
        let color_out = (!on_tv_plane)
            .then(|| colors(&self.out_primaries, &self.out_gamma, None))
            .flatten();
        let shown = match on_tv_plane {
            true => self.width.zip(self.height),
            false => self.output_width.zip(self.output_height),
        };
        let color = match (color_in, color_out) {
            (Some(from), Some(to)) if from != to => Some(format!("{from} → {to}")),
            (from, to) => from.or(to),
        };
        let display = join(vec![
            shown
                .filter(|(width, height)| *width > 0 && *height > 0)
                .map(|(width, height)| format!("{width}×{height}")),
            self.display_fps
                .filter(|rate| *rate > 0.0)
                .map(|rate| format!("{} Hz", fps(rate))),
        ]);
        let anime4k = session
            .anime4k
            .clone()
            .zip(self.shaders)
            .map(|(mode, applied)| {
                if applied {
                    mode
                } else {
                    t("player.stats_not_applied")
                }
            });
        let source = vec![
            ("player.stats_file", session.source.clone()),
            ("player.stats_addon", session.addon.clone()),
            (
                "player.stats_container",
                self.container.as_deref().map(container_name),
            ),
            ("player.subtitles", session.subtitles.clone()),
        ];
        let video = vec![
            ("player.stats_video_codec", codec),
            ("player.stats_picture", picture),
            ("player.stats_display", display),
            ("player.stats_decoder", decoder),
            ("player.stats_color", color),
            ("player.anime4k", anime4k),
        ];
        let audio_format = join(vec![
            self.sample_rate
                .map(|rate| format!("{:.1} kHz", rate as f64 / 1000.0)),
            self.channels.clone(),
            self.audio_bitrate.filter(|b| *b > 0.0).map(bitrate),
        ]);
        let audio = [
            vec![
                (
                    "player.stats_audio_codec",
                    audio_codec(self.audio.as_ref(), self.audio_codec.as_ref()),
                ),
                ("player.stats_format", audio_format),
            ],
            self.audio.as_ref().map(audio_rows).unwrap_or_default(),
        ]
        .concat();
        let network = vec![(
            "player.stats_buffer",
            join(vec![
                self.cache_seconds.map(|seconds| format!("{seconds:.0} s")),
                self.cache_speed.filter(|s| *s > 0.0).map(speed),
            ]),
        )];
        let timing = vec![
            (
                "player.stats_dropped",
                self.decoder_drops
                    .or(self.renderer_drops)
                    .map(|_| self.drops().to_string()),
            ),
            (
                "player.stats_delayed",
                self.vo_delayed.map(|delayed| delayed.to_string()),
            ),
            (
                "player.stats_avsync",
                self.avsync
                    .map(|value| format!("{:+.0} ms", value * 1000.0)),
            ),
        ];
        Rows {
            source,
            dovi: self.dovi.as_ref().and_then(dolby_vision),
            video,
            audio,
            network,
            timing,
        }
    }

    pub(super) fn sections(&self, session: &Session) -> Vec<StatsSection> {
        let rows = self.rows(session);
        let playback = [rows.network, rows.timing].concat();
        [
            section("player.stats_source", rows.source),
            section("player.stats_video", rows.video),
            rows.dovi,
            section("player.stats_audio", rows.audio),
            section("player.stats_playback", playback),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    pub(super) fn summary(
        &self,
        session: &Session,
        mut details: Vec<(&'static str, Option<String>)>,
    ) -> Vec<StatsSection> {
        let rows = self.rows(session);
        details.extend(rows.source);
        let video = [rows.video, rows.network].concat();
        let other = [details, rows.timing].concat();
        [
            section("settings.summary_video_network", video),
            section("settings.summary_audio", rows.audio),
            rows.dovi.map(|dovi| StatsSection {
                title: "settings.summary_dolby_vision".to_owned(),
                rows: dovi.rows,
            }),
            section("settings.summary_other", other),
        ]
        .into_iter()
        .flatten()
        .collect()
    }
}

struct Rows {
    source: Vec<(&'static str, Option<String>)>,
    dovi: Option<StatsSection>,
    video: Vec<(&'static str, Option<String>)>,
    audio: Vec<(&'static str, Option<String>)>,
    network: Vec<(&'static str, Option<String>)>,
    timing: Vec<(&'static str, Option<String>)>,
}

fn dolby_vision(map: &Value) -> Option<StatsSection> {
    let text = |key: &str| {
        map[key]
            .as_str()
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    };
    let number = |key: &str| map[key].as_f64();
    let int = |key: &str| map[key].as_i64();
    let nits = |key: &str| number(key).filter(|value| *value > 0.0);
    let profile = int("profile")
        .filter(|profile| *profile >= 0)
        .map(|profile| {
            let mut label = match int("compatibility").filter(|compat| *compat > 0) {
                Some(compat) => format!("{profile}.{compat}"),
                None => profile.to_string(),
            };
            if let Some(level) = int("level").filter(|level| *level > 0) {
                label.push_str(&format!(" · L{level}"));
            }
            if let Some(layer) = text("el-type") {
                label.push_str(&format!(" · {layer}"));
            }
            label
        });
    let mode = text("path").map(|path| match text("output") {
        Some(output) => format!("{path} → {output}"),
        None => path,
    });
    let mapping = match (text("cm-version"), text("trim-used")) {
        (Some(version), Some(trim)) => Some(format!("{version} · {trim}")),
        (version, trim) => version.or(trim),
    };
    let brightness = map["l1"]["max"].as_f64().map(|max| {
        let avg = map["l1"]["avg"].as_f64().unwrap_or(0.0);
        format!("{max:.0} / {avg:.0} nits")
    });
    let tonemap = nits("tonemap-target")
        .zip(nits("tonemap-source"))
        .map(|(target, source)| format!("{source:.0} → {target:.0} nits"));
    let mastering = nits("mastering-max").map(|max| {
        format!(
            "{:.4}–{max:.0} nits",
            number("mastering-min").unwrap_or(0.0)
        )
    });
    let light = nits("max-cll")
        .map(|cll| format!("{cll:.0} / {:.0} nits", number("max-fall").unwrap_or(0.0)));
    let hdr10_plus = map["hdr10-plus"]["peak"]
        .as_f64()
        .map(|peak| format!("{peak:.0} nits"));
    let rpus = int("rpus").filter(|rpus| *rpus > 0).map(|rpus| {
        let mut label = rpus.to_string();
        for (key, name) in [("rpu-errors", "errors"), ("missing-rpu", "missing")] {
            if let Some(count) = int(key).filter(|count| *count > 0) {
                label.push_str(&format!(" · {count} {name}"));
            }
        }
        label
    });
    let gpu =
        number("gpu-ms")
            .or_else(|| number("gpu-avg-ms"))
            .map(|ms| match number("gpu-p99-ms") {
                Some(p99) => format!("{ms:.2} ms · p99 {p99:.1} ms"),
                None => format!("{ms:.2} ms"),
            });
    section(
        "player.stats_dolby_vision",
        vec![
            ("player.stats_dv_profile", profile),
            ("player.stats_dv_path", mode),
            ("player.stats_dv_reason", text("reason")),
            ("player.stats_dv_mapping", mapping),
            ("player.stats_dv_brightness", brightness),
            ("player.stats_dv_tonemap", tonemap),
            ("player.stats_dv_mastering", mastering),
            ("player.stats_dv_light_level", light),
            ("player.stats_dv_hdr10_plus", hdr10_plus),
            ("player.stats_dv_rpus", rpus),
            ("player.stats_dv_gpu", gpu),
            ("player.stats_dv_error", text("error")),
        ],
    )
}

fn audio_codec(node: Option<&Value>, fallback: Option<&String>) -> Option<String> {
    let text = |key: &str| {
        node.and_then(|map| map["source"][key].as_str())
            .filter(|value| !value.is_empty())
    };
    let codec = text("codec").or(fallback.map(String::as_str))?;
    Some(match text("profile") {
        Some(profile) if profile.starts_with("DTS") || profile.starts_with("Dolby") => {
            profile.to_owned()
        }
        Some(profile) => format!("{} · {profile}", codec_name(codec)),
        None => codec_name(codec),
    })
}

fn audio_rows(map: &Value) -> Vec<(&'static str, Option<String>)> {
    let text = |value: &Value| value.as_str().filter(|v| !v.is_empty()).map(str::to_owned);
    let mode =
        text(&map["mode"]).map(
            |mode| match (mode.as_str(), text(&map["transcode-codec"])) {
                ("passthrough", _) => "Passthrough".to_owned(),
                ("transcode", Some(codec)) => format!("Transcoded {}", codec.to_uppercase()),
                _ => "PCM".to_owned(),
            },
        );
    let output = &map["output"];
    let output_label = text(&output["format"]).map(|format| match text(&output["ao"]) {
        Some(ao) => format!("{format} · {ao}"),
        None => format,
    });
    let path = match (mode, output_label) {
        (Some(mode), Some(label)) => Some(format!("{mode} → {label}")),
        (mode, label) => mode.or(label),
    };
    let failed = map["passthrough-failed"]
        .as_bool()
        .filter(|failed| *failed)
        .map(|_| "Yes".to_owned());
    vec![
        ("player.stats_audio_output", path),
        ("player.stats_audio_reason", text(&map["reason"])),
        ("player.stats_audio_passthrough_failed", failed),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn value(sections: &[StatsSection], label: &str) -> Option<String> {
        sections
            .iter()
            .flat_map(|section| &section.rows)
            .find(|(name, _)| name == label)
            .map(|(_, value)| value.clone())
    }

    #[test]
    fn a_film_on_the_tvs_own_plane_is_not_described_by_the_window() {
        let mut stats = PlaybackStats {
            width: Some(3840),
            height: Some(2160),
            gamma: Some("pq".to_owned()),
            primaries: Some("bt.2020".to_owned()),
            out_gamma: Some("srgb".to_owned()),
            out_primaries: Some("bt.709".to_owned()),
            output_width: Some(1920),
            output_height: Some(1080),
            tv_plane: Some(json!({"hdr10-plus": true})),
            ..PlaybackStats::default()
        };
        let row = |stats: &PlaybackStats, label: &str| {
            let rows = stats.rows(&Session::default()).video;
            rows.into_iter().find(|row| row.0 == label).and_then(|row| row.1).unwrap()
        };
        assert_eq!(row(&stats, "player.stats_display"), "3840×2160");
        assert!(row(&stats, "player.stats_color").starts_with("HDR10+ · BT.2020"));
        assert!(!row(&stats, "player.stats_color").contains('→'));
        assert!(stats.playing().hdr10_plus);

        stats.tv_plane = None;
        assert_eq!(row(&stats, "player.stats_display"), "1920×1080");
        assert!(row(&stats, "player.stats_color").contains("→ SDR"));
        assert!(!stats.playing().hdr10_plus);
    }

    #[test]
    fn summary_reads_in_plain_words() {
        let stats = PlaybackStats {
            container: Some("matroska,webm".to_owned()),
            video_codec: Some("hevc".to_owned()),
            hwdec: Some("no".to_owned()),
            gamma: Some("pq".to_owned()),
            primaries: Some("bt.2020".to_owned()),
            decoder_drops: Some(2),
            renderer_drops: Some(3),
            audio_codec: Some("eac3".to_owned()),
            audio: Some(json!({"source": {
                "codec": "eac3", "profile": "Dolby Digital Plus + Dolby Atmos"
            }})),
            shaders: Some(false),
            ..PlaybackStats::default()
        };
        let session = Session {
            language: "en".to_owned(),
            addon: Some("ExampleAddon".to_owned()),
            anime4k: Some("Mode A".to_owned()),
            ..Session::default()
        };
        let sections = stats.sections(&session);
        let shown = |label: &str| value(&sections, label).unwrap_or_default();
        assert_eq!(shown("player.stats_container"), "MKV");
        assert_eq!(shown("player.stats_video_codec"), "HEVC");
        assert_eq!(shown("player.stats_decoder"), "Software");
        assert_eq!(shown("player.stats_color"), "HDR (PQ) · BT.2020");
        assert_eq!(shown("player.stats_dropped"), "5");
        assert_eq!(
            shown("player.stats_audio_codec"),
            "Dolby Digital Plus + Dolby Atmos"
        );
        assert_eq!(shown("player.stats_addon"), "ExampleAddon");
        assert_eq!(shown("player.anime4k"), "Not applied");
    }
}
