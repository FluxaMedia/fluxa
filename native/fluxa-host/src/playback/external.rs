use crate::*;

pub(crate) struct Launch {
    pub(crate) url: String,
    pub(crate) title: String,
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) subtitles: Vec<String>,
    pub(crate) position: f64,
}

pub(crate) fn headers(value: Option<&Value>) -> Vec<(String, String)> {
    value
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter_map(|(name, value)| Some((name.clone(), value.as_str()?.to_owned())))
        .filter(|(name, value)| !name.contains(['\r', '\n']) && !value.contains(['\r', '\n']))
        .collect()
}

pub(crate) fn subtitles(stream: &Value) -> Vec<String> {
    stream
        .get("subtitles")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|subtitle| subtitle.get("url")?.as_str())
        .filter(|url| url.starts_with("http"))
        .map(ToOwned::to_owned)
        .collect()
}

pub(crate) fn preferred(settings: &fluxa_ui::SettingsModel) -> bool {
    settings.value("preferredPlayer").and_then(Value::as_str) == Some("external")
}

fn app(state: &RendererState) -> String {
    state
        .settings
        .value("externalPlayer")
        .and_then(Value::as_str)
        .unwrap_or("auto")
        .to_owned()
}

#[cfg(any(
    target_os = "android",
    target_os = "ios",
    target_os = "tvos",
    target_arch = "wasm32"
))]
pub(crate) fn open(state: &mut RendererState, launch: &Launch) -> bool {
    let headers: serde_json::Map<String, Value> = launch
        .headers
        .iter()
        .map(|(name, value)| (name.clone(), Value::from(value.as_str())))
        .collect();
    state.external_play = Some(
        json!({
            "app": app(state),
            "url": launch.url,
            "title": launch.title,
            "headers": headers,
            "subtitles": launch.subtitles,
            "positionMs": (launch.position * 1000.0) as i64,
        })
        .to_string(),
    );
    true
}

#[cfg(not(any(
    target_os = "android",
    target_os = "ios",
    target_os = "tvos",
    target_arch = "wasm32"
)))]
pub(crate) fn open(state: &mut RendererState, launch: &Launch) -> bool {
    let started = desktop::launch(&app(state), launch);
    if !started {
        crate::state::sync::show_notice(state, "toast.external_player_not_found");
    }
    started
}

#[cfg(not(any(
    target_os = "android",
    target_os = "ios",
    target_os = "tvos",
    target_arch = "wasm32"
)))]
mod desktop {
    use super::Launch;
    use std::process::{Command, Stdio};

    const AUTO: [&str; 5] = ["mpv", "iina", "vlc", "potplayer", "mpc-hc"];

    pub(super) fn launch(app: &str, launch: &Launch) -> bool {
        let wanted: &[&str] = match AUTO.iter().position(|name| *name == app) {
            Some(index) => &AUTO[index..=index],
            None => &AUTO,
        };
        wanted.iter().any(|name| {
            programs(name).into_iter().any(|program| {
                Command::new(program)
                    .args(arguments(name, launch))
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .map(|mut child| {
                        std::thread::spawn(move || {
                            let _ = child.wait();
                        });
                    })
                    .is_ok()
            })
        })
    }

    #[cfg(target_os = "windows")]
    fn programs(app: &str) -> Vec<String> {
        let installed: &[&str] = match app {
            "mpv" => &["mpv\\mpv.exe", "mpv.net\\mpvnet.exe"],
            "vlc" => &["VideoLAN\\VLC\\vlc.exe"],
            "potplayer" => &[
                "DAUM\\PotPlayer\\PotPlayerMini64.exe",
                "DAUM\\PotPlayer\\PotPlayerMini.exe",
            ],
            "mpc-hc" => &["MPC-HC\\mpc-hc64.exe", "MPC-HC\\mpc-hc.exe"],
            _ => return Vec::new(),
        };
        let mut found: Vec<String> = ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"]
            .iter()
            .filter_map(|root| std::env::var(root).ok())
            .flat_map(|root| installed.iter().map(move |path| format!("{root}\\{path}")))
            .collect();
        if app == "mpv" {
            found.push("mpv.exe".to_owned());
        }
        found
    }

    #[cfg(target_os = "macos")]
    fn programs(app: &str) -> Vec<String> {
        let paths: &[&str] = match app {
            "mpv" => &[
                "/opt/homebrew/bin/mpv",
                "/usr/local/bin/mpv",
                "/Applications/mpv.app/Contents/MacOS/mpv",
            ],
            "iina" => &["/Applications/IINA.app/Contents/MacOS/iina-cli"],
            "vlc" => &["/Applications/VLC.app/Contents/MacOS/VLC"],
            _ => &[],
        };
        paths.iter().map(|path| (*path).to_owned()).collect()
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    fn programs(app: &str) -> Vec<String> {
        match app {
            "mpv" | "vlc" => vec![app.to_owned()],
            _ => Vec::new(),
        }
    }

    pub(super) fn arguments(app: &str, launch: &Launch) -> Vec<String> {
        let header = |wanted: &str| {
            launch
                .headers
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(wanted))
                .map(|(_, value)| value)
        };
        let start = launch.position as u64;
        let mut arguments = vec![launch.url.clone()];
        match app {
            "mpv" | "iina" => {
                let prefix = if app == "iina" { "--mpv-" } else { "--" };
                arguments.push(format!("{prefix}force-media-title={}", launch.title));
                if start > 0 {
                    arguments.push(format!("{prefix}start={start}"));
                }
                for (name, value) in &launch.headers {
                    arguments.push(format!("{prefix}http-header-fields-append={name}: {value}"));
                }
                for subtitle in &launch.subtitles {
                    arguments.push(format!("{prefix}sub-files-append={subtitle}"));
                }
            }
            "vlc" => {
                arguments.push(format!("--meta-title={}", launch.title));
                if start > 0 {
                    arguments.push(format!("--start-time={start}"));
                }
                if let Some(agent) = header("user-agent") {
                    arguments.push(format!("--http-user-agent={agent}"));
                }
                if let Some(referrer) = header("referer") {
                    arguments.push(format!("--http-referrer={referrer}"));
                }
            }
            "potplayer" if start > 0 => arguments.push(format!(
                "/seek={:02}:{:02}:{:02}",
                start / 3600,
                start / 60 % 60,
                start % 60
            )),
            "mpc-hc" if start > 0 => {
                arguments.push("/start".to_owned());
                arguments.push((start * 1000).to_string());
            }
            _ => {}
        }
        arguments
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn resume_point_and_headers_reach_mpv_and_vlc() {
            let launch = Launch {
                url: "https://example.com/a.mkv".to_owned(),
                title: "A".to_owned(),
                headers: vec![("Referer".to_owned(), "https://example.com/".to_owned())],
                subtitles: Vec::new(),
                position: 3725.4,
            };
            let mpv = arguments("mpv", &launch);
            assert!(mpv.contains(&"--start=3725".to_owned()));
            assert!(
                mpv.contains(
                    &"--http-header-fields-append=Referer: https://example.com/".to_owned()
                )
            );
            let vlc = arguments("vlc", &launch);
            assert!(vlc.contains(&"--http-referrer=https://example.com/".to_owned()));
            assert!(arguments("potplayer", &launch).contains(&"/seek=01:02:05".to_owned()));
        }
    }
}
