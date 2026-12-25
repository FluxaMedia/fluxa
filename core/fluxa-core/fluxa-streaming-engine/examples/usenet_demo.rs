#[path = "../tests/support/mod.rs"]
mod support;

use std::path::{Path, PathBuf};
use std::time::Duration;

use fluxa_streaming_engine::usenet_engine::{self, NntpServer, Settings};
use support::{Behaviour, PASSWORD, Rar, USER};

const USAGE: &str =
    "usage: usenet_demo [plain|rar4|rar5] [--delay=MS] [--mbps=N] [--no-player] [--mpv=ARG]...";

fn generate(video: &Path) -> Result<(), Box<dyn std::error::Error>> {
    if video.exists() {
        return Ok(());
    }
    eprintln!("generating {}", video.display());
    let partial = video.with_extension("partial.mkv");
    let status = std::process::Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "lavfi", "-i"])
        .arg("testsrc2=size=1280x720:rate=30:duration=180")
        .args(["-f", "lavfi", "-i"])
        .arg("sine=frequency=330:beep_factor=4:duration=180")
        .args([
            "-c:v", "libx264", "-preset", "veryfast", "-b:v", "2M", "-g", "60",
        ])
        .args(["-c:a", "aac", "-shortest"])
        .arg(&partial)
        .status()?;
    if !status.success() {
        return Err("ffmpeg could not generate the test video".into());
    }
    std::fs::rename(partial, video)?;
    Ok(())
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut layout = "plain".to_owned();
    let mut behaviour = Behaviour::default();
    let mut player = true;
    let mut player_args = Vec::new();
    for arg in std::env::args().skip(1) {
        if let Some(ms) = arg.strip_prefix("--delay=") {
            behaviour.delay = Duration::from_millis(ms.parse()?);
        } else if let Some(mbps) = arg.strip_prefix("--mbps=") {
            let mbps: u64 = mbps.parse()?;
            behaviour.bytes_per_second = Some((mbps * 125_000).max(1));
        } else if let Some(extra) = arg.strip_prefix("--mpv=") {
            player_args.push(extra.to_owned());
        } else if arg == "--no-player" {
            player = false;
        } else if ["plain", "rar4", "rar5"].contains(&arg.as_str()) {
            layout = arg;
        } else {
            return Err(USAGE.into());
        }
    }

    let cache = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
        .ok_or("HOME is not set")?
        .join("fluxa-usenet-demo");
    std::fs::create_dir_all(&cache)?;
    let video = cache.join("demo.mkv");
    generate(&video)?;

    let data = std::fs::read(&video)?;
    let per_volume = data.len().div_ceil(20);
    let files = match layout.as_str() {
        "rar4" => support::rar_set(Rar::Rar4, "demo.mkv", &data, per_volume),
        "rar5" => support::rar_set(Rar::Rar5, "demo.mkv", &data, per_volume),
        _ => vec![("demo.mkv".to_owned(), data)],
    };
    let post = support::post(&files, 700_000);
    let nzb = cache.join(format!("{layout}.nzb"));
    std::fs::write(&nzb, &post.nzb)?;
    let mock = support::serve(post.articles, behaviour, 0).await;

    let server = NntpServer {
        host: "127.0.0.1".into(),
        port: mock.port,
        tls: false,
        username: USER.into(),
        password: PASSWORD.into(),
        connections: 8,
        trusted_fingerprint: None,
    };
    let stream =
        usenet_engine::open(post.nzb.as_bytes(), vec![server], Settings::default()).await?;
    eprintln!(
        "{layout}: {} ({} bytes), NZB at {}",
        stream.name,
        stream.size,
        nzb.display()
    );
    println!("{}", stream.url);
    if !player {
        eprintln!("Ctrl-C to stop");
        return std::future::pending().await;
    }
    let status = tokio::process::Command::new("mpv")
        .args(["--force-window=immediate", "--osd-level=2"])
        .args(player_args)
        .arg(&stream.url)
        .status()
        .await?;
    eprintln!("mpv exited with {status}");
    Ok(())
}
