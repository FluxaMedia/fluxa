#[path = "../tests/support/mod.rs"]
mod support;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use fluxa_streaming_engine::usenet_engine::{self, NntpServer, Settings};
use support::{Behaviour, PASSWORD, Rar, USER};

const USAGE: &str =
    "usage: usenet_demo [plain|rar4|rar5|app] [--delay=MS] [--mbps=N] [--no-player] [--mpv=ARG]...";

const NNTP_PORT: u16 = 11119;
const WEB_PORT: u16 = 11118;
const API_KEY: &str = "demo";
const MOVIE: &str = "tt99999999";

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

fn release(
    name: &str,
    files: &[(String, Vec<u8>)],
    articles: &mut HashMap<String, Vec<u8>>,
) -> (support::Post, String) {
    let mut post = support::post(files, 700_000);
    let prefix = "<segment bytes=\"";
    let renamed = |id: &str| format!("{name}.{id}");
    let mut nzb = String::new();
    for line in post.nzb.lines() {
        match line.starts_with(prefix).then(|| line.split_once("\">")) {
            Some(Some((head, tail))) => {
                let id = tail.trim_end_matches("</segment>");
                nzb.push_str(&format!("{head}\">{}</segment>\n", renamed(id)));
            }
            _ => {
                nzb.push_str(line);
                nzb.push('\n');
            }
        }
    }
    for (id, body) in post.articles.drain() {
        articles.insert(renamed(&id), body);
    }
    (post, nzb)
}

fn feed(releases: &[(&str, &str, String, usize)]) -> String {
    let items: String = releases
        .iter()
        .map(|(id, title, _, size)| {
            format!(
                "<item><title>{title}</title><enclosure url=\"http://127.0.0.1:{WEB_PORT}/api?t=get&amp;id={id}&amp;apikey={API_KEY}\" length=\"{size}\" type=\"application/x-nzb\"/></item>"
            )
        })
        .collect();
    format!("<?xml version=\"1.0\"?><rss version=\"2.0\"><channel>{items}</channel></rss>")
}

fn answer(
    target: &str,
    releases: &[(&str, &str, String, usize)],
) -> Option<(&'static str, String)> {
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let value = |key: &str| {
        query
            .split('&')
            .filter_map(|pair| pair.split_once('='))
            .find_map(|(name, value)| (name == key).then_some(value))
    };
    let movie = format!(
        r#"{{"id":"{MOVIE}","type":"movie","name":"Usenet Demo","description":"Test pattern served by the mock provider."}}"#
    );
    match path {
        "/manifest.json" => Some((
            "application/json",
            r#"{"id":"fluxa.usenet.demo","version":"1.0.0","name":"Usenet demo","description":"Local demo catalog","resources":["catalog","meta"],"types":["movie"],"idPrefixes":["tt"],"catalogs":[{"type":"movie","id":"demo","name":"Usenet demo"}]}"#.to_owned(),
        )),
        "/catalog/movie/demo.json" => {
            Some(("application/json", format!(r#"{{"metas":[{movie}]}}"#)))
        }
        _ if path == format!("/meta/movie/{MOVIE}.json") => {
            Some(("application/json", format!(r#"{{"meta":{movie}}}"#)))
        }
        "/api" if value("apikey") != Some(API_KEY) => Some((
            "application/xml",
            r#"<error code="100" description="bad key"/>"#.to_owned(),
        )),
        "/api" if value("t") == Some("get") => releases
            .iter()
            .find(|release| value("id") == Some(release.0))
            .map(|release| ("application/x-nzb", release.2.clone())),
        "/api" => Some(("application/rss+xml", feed(releases))),
        _ => None,
    }
}

async fn reply(mut socket: TcpStream, releases: Arc<Vec<(&str, &str, String, usize)>>) {
    let mut request = vec![0; 8192];
    let Ok(len) = socket.read(&mut request).await else {
        return;
    };
    let request = String::from_utf8_lossy(&request[..len]);
    let target = request.split_whitespace().nth(1).unwrap_or("/");
    eprintln!("web {target}");
    let (status, kind, body) = match answer(target, &releases) {
        Some((kind, body)) => ("200 OK", kind, body),
        None => ("404 Not Found", "text/plain", String::new()),
    };
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: *\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = socket.write_all(head.as_bytes()).await;
    let _ = socket.write_all(body.as_bytes()).await;
}

async fn serve_app(data: Vec<u8>, behaviour: Behaviour) -> Result<(), Box<dyn std::error::Error>> {
    let size = data.len();
    let mut articles = HashMap::new();
    let (_, broken) = release(
        "broken",
        &[("demo.mkv".to_owned(), data.clone())],
        &mut articles,
    );
    let last = broken
        .rsplit("\">")
        .next()
        .and_then(|tail| tail.split("</segment>").next())
        .ok_or("the demo NZB has no segments")?
        .to_owned();
    articles.remove(&last);
    let volumes = support::rar_set(Rar::Rar5, "demo.mkv", &data, size.div_ceil(20));
    let (_, good) = release("good", &volumes, &mut articles);
    let releases = Arc::new(vec![
        ("broken", "Usenet Demo 2160p missing articles", broken, size),
        ("good", "Usenet Demo 1080p RAR set", good, size),
    ]);
    let _mock = support::serve(articles, behaviour, NNTP_PORT).await;
    let web = TcpListener::bind(("127.0.0.1", WEB_PORT)).await?;
    println!(
        "Mock provider and indexer are running. Ctrl-C to stop.

In Fluxa, started with a throwaway data folder:
  FLUXA_DATA_DIR=~/.cache/fluxa-usenet-demo/app-data cargo run --manifest-path native/Cargo.toml -p fluxa-desktop

1. Settings > Addons: add http://127.0.0.1:{WEB_PORT}/manifest.json
2. Settings > Usenet, news server: host 127.0.0.1, port {NNTP_PORT}, username {USER}, password {PASSWORD}, no TLS
3. Settings > Usenet, indexer: http://127.0.0.1:{WEB_PORT} with API key {API_KEY}
4. Open \"Usenet Demo\" on Home and pick the 2160p source. It has a missing article, so Fluxa moves on to the RAR set."
    );
    loop {
        let (socket, _) = web.accept().await?;
        tokio::spawn(reply(socket, releases.clone()));
    }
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
        } else if ["plain", "rar4", "rar5", "app"].contains(&arg.as_str()) {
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
    if layout == "app" {
        return serve_app(data, behaviour).await;
    }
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
