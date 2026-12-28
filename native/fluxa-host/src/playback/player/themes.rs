use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, OnceLock};

use serde_json::Value;

static FOLDER: OnceLock<PathBuf> = OnceLock::new();

pub(crate) fn keep_in(folder: PathBuf) {
    let _ = FOLDER.set(folder);
}

pub(super) struct Part {
    pub kind: String,
    pub start: f64,
    pub length: f64,
}

pub(super) struct Episode {
    pub show: String,
    pub season: i64,
    pub episode: i64,
    pub duration: f64,
}

pub(super) struct Nearby {
    pub episode: i64,
    pub urls: Arc<OnceLock<Vec<String>>>,
    pub ask: Box<dyn FnOnce() -> Vec<String> + Send>,
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
pub(super) fn listen(
    _url: &str,
    _episode: Episode,
    _part: Part,
    _nearby: Option<Nearby>,
) -> Option<Receiver<Option<Value>>> {
    None
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
pub(super) fn listen(
    url: &str,
    episode: Episode,
    part: Part,
    nearby: Option<Nearby>,
) -> Option<Receiver<Option<Value>>> {
    let folder = FOLDER.get()?.clone();
    let url = url.to_owned();
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = sender.send(desktop::find(&folder, &url, &episode, &part, nearby));
    });
    Some(receiver)
}

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
mod desktop {
    use super::{Episode, Nearby, Part};
    use fluxa_core::player::theme_prints::{ThemePrint, shared_theme};
    use rusty_chromaprint::{Configuration, Fingerprinter};
    use serde_json::{Value, json};
    use std::path::Path;

    const RATE: u32 = 16_000;
    const KEPT_PRINTS: usize = 400;
    const COMPARED: usize = 6;
    const QUIET_ITEMS: usize = 21;

    fn quiet(samples: &[i16], item_seconds: f64) -> Vec<bool> {
        let block = (f64::from(RATE) * item_seconds) as usize;
        let levels: Vec<f64> = samples
            .chunks(block.max(1))
            .map(|chunk| {
                let power: f64 = chunk.iter().map(|s| f64::from(*s).powi(2)).sum();
                (power / chunk.len() as f64).sqrt()
            })
            .collect();
        let mut sorted = levels.clone();
        sorted.sort_by(f64::total_cmp);
        let loud = sorted.get(sorted.len() * 9 / 10).copied().unwrap_or(0.0);
        let floor = (loud * 0.002).max(3.0);
        levels
            .windows(QUIET_ITEMS)
            .map(|window| window.iter().filter(|level| **level < floor).count() * 2 > QUIET_ITEMS)
            .collect()
    }

    pub(super) fn print(start: f64, samples: &[i16]) -> Option<ThemePrint> {
        let configuration = Configuration::preset_test2();
        let item_seconds = f64::from(configuration.item_duration_in_seconds());
        let mut printer = Fingerprinter::new(&configuration);
        printer.start(RATE, 1).ok()?;
        printer.consume(samples);
        printer.finish();
        let mut items = printer.fingerprint().to_vec();
        for (item, quiet) in items.iter_mut().zip(quiet(samples, item_seconds)) {
            if quiet {
                *item = 0;
            }
        }
        Some(ThemePrint {
            start,
            item_seconds,
            items,
        })
    }

    fn name(episode: &Episode, part: &Part) -> String {
        format!(
            "{}-{}-{}-{}-{:.0}",
            part.kind, episode.show, episode.season, episode.episode, episode.duration
        )
    }

    fn save(path: &Path, print: &ThemePrint) -> std::io::Result<()> {
        let mut bytes = print.start.to_le_bytes().to_vec();
        bytes.extend(print.item_seconds.to_le_bytes());
        bytes.extend(print.items.iter().flat_map(|item| item.to_le_bytes()));
        std::fs::write(path, bytes)
    }

    fn load(path: &Path) -> Option<ThemePrint> {
        let bytes = std::fs::read(path).ok()?;
        let (start, rest) = bytes.split_first_chunk::<8>()?;
        let (item_seconds, rest) = rest.split_first_chunk::<8>()?;
        Some(ThemePrint {
            start: f64::from_le_bytes(*start),
            item_seconds: f64::from_le_bytes(*item_seconds),
            items: rest
                .chunks_exact(4)
                .filter_map(|item| Some(u32::from_le_bytes(item.try_into().ok()?)))
                .collect(),
        })
    }

    fn neighbours(folder: &Path, episode: &Episode, part: &Part) -> Vec<ThemePrint> {
        let season = format!("{}-{}-{}-", part.kind, episode.show, episode.season);
        let mut found: Vec<(i64, std::path::PathBuf)> = std::fs::read_dir(folder)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().into_string().ok()?;
                let number: i64 = name
                    .strip_prefix(&season)?
                    .split('-')
                    .next()?
                    .parse()
                    .ok()?;
                (number != episode.episode)
                    .then(|| ((number - episode.episode).abs(), entry.path()))
            })
            .collect();
        found.sort();
        found
            .iter()
            .take(COMPARED)
            .filter_map(|(_, path)| load(path))
            .collect()
    }

    fn prune(folder: &Path) {
        let mut files: Vec<_> = std::fs::read_dir(folder)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
            .collect();
        files.sort();
        let extra = files.len().saturating_sub(KEPT_PRINTS);
        for (_, path) in files.iter().take(extra) {
            let _ = std::fs::remove_file(path);
        }
    }

    fn hear(folder: &Path, url: &str, name: &str, start: f64, length: f64) -> Option<ThemePrint> {
        let path = folder.join(name);
        if let Some(print) = load(&path) {
            return Some(print);
        }
        let samples = fluxa_mpv::record(url, start, length)?;
        let print = print(start, &samples)?;
        std::fs::create_dir_all(folder).ok()?;
        save(&path, &print).ok()?;
        prune(folder);
        Some(print)
    }

    fn hear_nearby(
        folder: &Path,
        episode: &Episode,
        part: &Part,
        nearby: Nearby,
    ) -> Option<ThemePrint> {
        let start = if part.start > 0.0 { -part.length } else { 0.0 };
        let other = Episode {
            show: episode.show.clone(),
            season: episode.season,
            episode: nearby.episode,
            duration: 0.0,
        };
        let name = name(&other, part);
        nearby
            .urls
            .get_or_init(nearby.ask)
            .iter()
            .find_map(|url| hear(folder, url, &name, start, part.length))
    }

    pub(super) fn find(
        folder: &Path,
        url: &str,
        episode: &Episode,
        part: &Part,
        nearby: Option<Nearby>,
    ) -> Option<Value> {
        let current = hear(folder, url, &name(episode, part), part.start, part.length)?;
        let mut known = neighbours(folder, episode, part);
        if known.is_empty() {
            known.extend(nearby.and_then(|nearby| hear_nearby(folder, episode, part, nearby)));
        }
        let theme = known
            .iter()
            .find_map(|previous| shared_theme(&current, previous))?;
        Some(json!({
            "type": part.kind,
            "startTime": (theme.start * 1000.0) as i64,
            "endTime": (theme.end * 1000.0) as i64,
        }))
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    #[ignore = "needs FLUXA_TEST_THEMES"]
    fn recorded_endings_match() {
        let folder = std::env::var("FLUXA_TEST_THEMES").expect("FLUXA_TEST_THEMES");
        let read = |name: &str| {
            let bytes = std::fs::read(format!("{folder}/{name}.pcm")).expect("pcm");
            let samples: Vec<i16> = bytes
                .chunks_exact(2)
                .map(|pair| i16::from_le_bytes([pair[0], pair[1]]))
                .collect();
            desktop::print(1000.0, &samples).expect("print")
        };
        for pair in std::env::var("FLUXA_TEST_PAIRS").expect("pairs").split(',') {
            let (current, previous) = pair.split_once(':').expect("pair");
            let theme =
                fluxa_core::player::theme_prints::shared_theme(&read(current), &read(previous));
            println!("{pair} {theme:?}");
        }
    }
}
