use crate::*;

pub(crate) type Report = Option<std::sync::mpsc::Receiver<(f64, f64)>>;

pub(crate) fn runtime_seconds(text: &str) -> Option<f64> {
    let numbers: Vec<f64> = text
        .split(|c: char| !c.is_ascii_digit())
        .filter_map(|part| part.parse().ok())
        .collect();
    let minutes = match numbers[..] {
        [hours] if text.trim_end().ends_with('h') => hours * 60.0,
        [minutes] => minutes,
        [hours, minutes, ..] => hours * 60.0 + minutes,
        [] => return None,
    };
    Some(minutes * 60.0).filter(|seconds| *seconds > 0.0)
}

pub(crate) struct Launch {
    pub(crate) url: String,
    pub(crate) title: String,
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) subtitles: Vec<String>,
    pub(crate) position: f64,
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
pub(crate) fn open(state: &mut RendererState, launch: &Launch) -> Report {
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
    None
}

#[cfg(not(any(
    target_os = "android",
    target_os = "ios",
    target_os = "tvos",
    target_arch = "wasm32"
)))]
pub(crate) fn open(state: &mut RendererState, launch: &Launch) -> Report {
    let report = desktop::launch(&app(state), launch);
    if report.is_none() {
        crate::state::sync::show_notice(state, "toast.external_player_not_found");
    }
    report
}

#[cfg(not(any(
    target_os = "android",
    target_os = "ios",
    target_os = "tvos",
    target_arch = "wasm32"
)))]
mod desktop {
    use super::Launch;
    use base64::Engine;
    use std::hash::{BuildHasher, Hasher, RandomState};
    use std::io::{Read, Write};
    use std::net::{SocketAddr, TcpListener, TcpStream};
    use std::path::PathBuf;
    use std::process::{Child, Command, Stdio};
    use std::sync::mpsc::{Receiver, channel};
    use std::time::Duration;

    const AUTO: [&str; 5] = ["mpv", "iina", "vlc", "potplayer", "mpc-hc"];

    const MPV_REPORT: &str = r#"local out = mp.get_opt("fluxa-out")
local position, duration
mp.observe_property("time-pos", "number", function(_, value) position = value or position end)
mp.observe_property("duration", "number", function(_, value) duration = value or duration end)
mp.register_event("shutdown", function()
  local file = position and duration and io.open(out, "w")
  if file then
    file:write(position, " ", duration)
    file:close()
  end
end)
"#;

    enum Watch {
        Script(PathBuf),
        Http { port: u16, password: String },
        Nothing,
    }

    pub(super) fn launch(app: &str, launch: &Launch) -> Option<Receiver<(f64, f64)>> {
        let wanted: &[&str] = match AUTO.iter().position(|name| *name == app) {
            Some(index) => &AUTO[index..=index],
            None => &AUTO,
        };
        wanted.iter().find_map(|name| {
            programs(name).into_iter().find_map(|program| {
                let mut arguments = arguments(name, launch);
                let watch = watch(name, &mut arguments);
                let child = Command::new(program)
                    .args(arguments)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .ok()?;
                Some(follow(child, watch))
            })
        })
    }

    fn token() -> u64 {
        RandomState::new().build_hasher().finish()
    }

    fn watch(app: &str, arguments: &mut Vec<String>) -> Watch {
        match app {
            "mpv" | "iina" => {
                let id = token();
                let script = std::env::temp_dir().join(format!("fluxa-{id:x}.lua"));
                let out = script.with_extension("pos");
                if std::fs::write(&script, MPV_REPORT).is_err() {
                    return Watch::Nothing;
                }
                let prefix = if app == "iina" { "--mpv-" } else { "--" };
                if app == "iina" {
                    arguments.push("--keep-running".to_owned());
                }
                arguments.push(format!("{prefix}script={}", script.display()));
                arguments.push(format!(
                    "{prefix}script-opts-append=fluxa-out={}",
                    out.display()
                ));
                Watch::Script(script)
            }
            "vlc" => {
                let Ok(port) = TcpListener::bind("127.0.0.1:0")
                    .and_then(|listener| listener.local_addr())
                    .map(|address| address.port())
                else {
                    return Watch::Nothing;
                };
                let password = format!("{:x}{:x}", token(), token());
                arguments.extend([
                    "--extraintf=http".to_owned(),
                    "--http-host=127.0.0.1".to_owned(),
                    format!("--http-port={port}"),
                    format!("--http-password={password}"),
                ]);
                if !cfg!(target_os = "macos") {
                    arguments.push("--no-one-instance".to_owned());
                }
                Watch::Http { port, password }
            }
            _ => Watch::Nothing,
        }
    }

    fn follow(mut child: Child, watch: Watch) -> Receiver<(f64, f64)> {
        let (sender, receiver) = channel();
        std::thread::spawn(move || {
            let reached = match watch {
                Watch::Script(script) => {
                    let _ = child.wait();
                    let out = script.with_extension("pos");
                    let written = std::fs::read_to_string(&out).ok();
                    let _ = std::fs::remove_file(&script);
                    let _ = std::fs::remove_file(&out);
                    written.and_then(|written| {
                        let (position, duration) = written.split_once(' ')?;
                        Some((position.parse().ok()?, duration.parse().ok()?))
                    })
                }
                Watch::Http { port, password } => {
                    let mut reached = None;
                    while matches!(child.try_wait(), Ok(None)) {
                        if let Some(status) = vlc_status(port, &password) {
                            reached = Some(status);
                        }
                        std::thread::sleep(Duration::from_secs(1));
                    }
                    reached
                }
                Watch::Nothing => {
                    let _ = child.wait();
                    None
                }
            };
            if let Some(reached) = reached {
                let _ = sender.send(reached);
            }
        });
        receiver
    }

    fn vlc_status(port: u16, password: &str) -> Option<(f64, f64)> {
        let address = SocketAddr::from(([127, 0, 0, 1], port));
        let timeout = Duration::from_secs(1);
        let mut stream = TcpStream::connect_timeout(&address, timeout).ok()?;
        stream.set_read_timeout(Some(timeout)).ok()?;
        let key = base64::engine::general_purpose::STANDARD.encode(format!(":{password}"));
        write!(
            stream,
            "GET /requests/status.json HTTP/1.0\r\nHost: 127.0.0.1\r\nAuthorization: Basic {key}\r\n\r\n"
        )
        .ok()?;
        let mut reply = String::new();
        stream.read_to_string(&mut reply).ok()?;
        playing(reply.split_once("\r\n\r\n")?.1)
    }

    fn playing(body: &str) -> Option<(f64, f64)> {
        let status: serde_json::Value = serde_json::from_str(body).ok()?;
        let time = status.get("time")?.as_f64()?;
        let length = status.get("length")?.as_f64()?;
        (time > 0.0 && length > 0.0).then_some((time, length))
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
        fn vlc_position_is_read_only_while_something_plays() {
            assert_eq!(
                playing(r#"{"time":61,"length":1200}"#),
                Some((61.0, 1200.0))
            );
            assert_eq!(playing(r#"{"time":0,"length":0}"#), None);
            assert_eq!(super::super::runtime_seconds("1h12min"), Some(4320.0));
            assert_eq!(super::super::runtime_seconds("118 min"), Some(7080.0));
        }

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
