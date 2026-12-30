use crate::executor::BundledRoots;
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;
use web_time::Instant;

pub const INTERNET_URL: &str = "https://speed.cloudflare.com/__down?bytes=200000000";

#[derive(Clone, Debug, PartialEq)]
pub struct Speed {
    pub mbps: f64,
    pub bytes: u64,
    pub seconds: f64,
    pub first_byte_ms: u64,
    pub ranged: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SpeedUpdate {
    Progress(f64),
    Done(Speed),
    Failed(String),
}

pub fn measure(
    url: &str,
    headers: Vec<(String, String)>,
    window: Duration,
) -> Receiver<SpeedUpdate> {
    let (sender, receiver) = channel();
    let url = url.to_owned();
    std::thread::spawn(move || {
        let outcome = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|error| error.to_string())
            .and_then(|runtime| {
                runtime.block_on(run(&url, &headers, window, |mbps| {
                    let _ = sender.send(SpeedUpdate::Progress(mbps));
                }))
            });
        let _ = sender.send(match outcome {
            Ok(speed) => SpeedUpdate::Done(speed),
            Err(error) => SpeedUpdate::Failed(error),
        });
    });
    receiver
}

async fn run(
    url: &str,
    headers: &[(String, String)],
    window: Duration,
    progress: impl Fn(f64),
) -> Result<Speed, String> {
    let client = reqwest::Client::builder()
        .bundled_roots()
        .connect_timeout(Duration::from_secs(10))
        .build()
        .map_err(|error| error.to_string())?;
    let mut request = client.get(url).header("Range", "bytes=0-");
    for (name, value) in headers {
        request = request.header(name.as_str(), value.as_str());
    }
    let started = Instant::now();
    let mut response = request.send().await.map_err(|error| error.to_string())?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("HTTP {}", status.as_u16()));
    }
    let ranged = status.as_u16() == 206;
    let first_byte_ms = started.elapsed().as_millis() as u64;
    let begun = Instant::now();
    let mut bytes = 0u64;
    let mut reported = Instant::now();
    loop {
        let remaining = window.saturating_sub(begun.elapsed());
        if remaining.is_zero() {
            break;
        }
        match tokio::time::timeout(remaining, response.chunk()).await {
            Ok(Ok(Some(chunk))) => bytes += chunk.len() as u64,
            Ok(Ok(None)) | Err(_) => break,
            Ok(Err(error)) => {
                if bytes == 0 {
                    return Err(error.to_string());
                }
                break;
            }
        }
        if reported.elapsed() >= Duration::from_millis(250) {
            reported = Instant::now();
            progress(mbps(bytes, begun.elapsed()));
        }
    }
    let elapsed = begun.elapsed();
    if bytes == 0 {
        return Err("no data".into());
    }
    Ok(Speed {
        mbps: mbps(bytes, elapsed),
        bytes,
        seconds: elapsed.as_secs_f64(),
        first_byte_ms,
        ranged,
    })
}

fn mbps(bytes: u64, elapsed: Duration) -> f64 {
    bytes as f64 * 8.0 / 1_000_000.0 / elapsed.as_secs_f64().max(0.001)
}
