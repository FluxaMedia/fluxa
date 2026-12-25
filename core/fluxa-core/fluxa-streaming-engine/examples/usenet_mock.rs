#[path = "../tests/support/mod.rs"]
mod support;

use std::path::PathBuf;

use support::{Behaviour, PASSWORD, Rar, USER};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let usage = "usage: usenet_mock <video> <out.nzb> [rar4|rar5]";
    let video = PathBuf::from(args.next().ok_or(usage)?);
    let out = PathBuf::from(args.next().ok_or(usage)?);
    let name = video
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or(usage)?
        .to_owned();
    let data = std::fs::read(&video)?;
    let per_volume = data.len().div_ceil(20).max(1 << 20);
    let files = match args.next().as_deref() {
        Some("rar4") => support::rar_set(Rar::Rar4, &name, &data, per_volume),
        Some("rar5") => support::rar_set(Rar::Rar5, &name, &data, per_volume),
        _ => vec![(name, data)],
    };
    let post = support::post(&files, 700_000);
    std::fs::write(&out, &post.nzb)?;
    let mock = support::serve(post.articles, Behaviour::default(), 0).await;
    println!(
        "NNTP_HOST=127.0.0.1 NNTP_PORT={} NNTP_TLS=0 NNTP_USER={USER} NNTP_PASSWORD='{PASSWORD}'",
        mock.port
    );
    std::future::pending().await
}
