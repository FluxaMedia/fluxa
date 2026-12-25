use fluxa_streaming_engine::usenet_engine::{self, NntpServer, Settings};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args()
        .nth(1)
        .ok_or("usage: usenet_play <file.nzb>")?;
    let var = |name: &str| std::env::var(name).unwrap_or_default();
    let tls = var("NNTP_TLS") != "0";
    let server = NntpServer {
        host: std::env::var("NNTP_HOST").map_err(|_| "set NNTP_HOST")?,
        port: var("NNTP_PORT")
            .parse()
            .unwrap_or(if tls { 563 } else { 119 }),
        tls,
        username: var("NNTP_USER"),
        password: var("NNTP_PASSWORD"),
        connections: var("NNTP_CONNECTIONS").parse().unwrap_or(10),
        trusted_fingerprint: None,
    };
    let nzb = std::fs::read(path)?;
    let stream = usenet_engine::open(&nzb, vec![server], Settings::default()).await?;
    eprintln!("{} ({} bytes), Ctrl-C to stop", stream.name, stream.size);
    println!("{}", stream.url);
    std::future::pending().await
}
