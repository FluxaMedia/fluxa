mod content;
mod crypt;
mod data;
mod fetch;
mod file;
mod http;
mod nzb;
mod rar;
mod sevenz;

use std::sync::Arc;
use std::time::Duration;

use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

use content::{Content, Reader};
use fetch::Fetcher;

pub use fetch::probe;

#[derive(Clone)]
pub struct NntpServer {
    pub host: String,
    pub port: u16,
    pub tls: bool,
    pub username: String,
    pub password: String,
    pub connections: usize,
    pub trusted_fingerprint: Option<String>,
}

#[derive(Clone, Copy)]
pub struct Settings {
    pub cache_bytes: usize,
    pub read_ahead: usize,
    pub pipeline: usize,
    pub stall: Duration,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            cache_bytes: 64 << 20,
            read_ahead: 24,
            pipeline: 4,
            stall: Duration::from_secs(20),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UsenetError {
    InvalidNzb(String),
    NoVideo,
    Connection(String),
    Authentication,
    TooManyConnections,
    MissingArticle(String),
    BadArticle(String),
    BadArchive(String),
    UnsupportedArchive(&'static str),
    Password,
}

impl std::fmt::Display for UsenetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidNzb(why) => write!(f, "invalid NZB: {why}"),
            Self::NoVideo => write!(f, "the NZB holds no playable video"),
            Self::Connection(why) => write!(f, "Usenet connection failed: {why}"),
            Self::Authentication => write!(f, "Usenet provider authentication failed"),
            Self::TooManyConnections => write!(f, "Usenet provider refused more connections"),
            Self::MissingArticle(id) => write!(f, "article {id} is missing from the provider"),
            Self::BadArticle(why) => write!(f, "bad article: {why}"),
            Self::BadArchive(why) => write!(f, "bad archive: {why}"),
            Self::UnsupportedArchive(what) => write!(f, "unsupported archive: {what}"),
            Self::Password => write!(f, "the archive password is missing or wrong"),
        }
    }
}

impl std::error::Error for UsenetError {}

pub struct Stream {
    pub url: String,
    pub name: String,
    pub size: u64,
    fetcher: Arc<Fetcher>,
    shutdown: CancellationToken,
}

impl Stream {
    pub fn articles_downloaded(&self) -> usize {
        self.fetcher.downloads()
    }

    pub fn failure(&self) -> Option<UsenetError> {
        self.fetcher.failure()
    }

    pub fn cached_bytes(&self) -> usize {
        self.fetcher.cached_bytes()
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.shutdown.cancel();
        self.fetcher.close();
    }
}

pub async fn open(
    nzb: &[u8],
    providers: Vec<NntpServer>,
    settings: Settings,
) -> Result<Stream, UsenetError> {
    let nzb = nzb::parse(nzb)?;
    let fetcher = Fetcher::start(providers, settings)?;
    let shutdown = CancellationToken::new();
    let opened = async {
        let content = Arc::new(Content::open(&fetcher, nzb.files, nzb.password).await?);
        Reader::new(content.clone(), fetcher.clone(), content.size - 1)
            .chunk(1)
            .await?;
        fetcher.fill_holes();
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|e| UsenetError::Connection(e.to_string()))?;
        let url = http::serve(listener, content.clone(), fetcher.clone(), shutdown.clone())?;
        Ok((content, url))
    }
    .await;
    match opened {
        Ok((content, url)) => Ok(Stream {
            url,
            name: content.name.clone(),
            size: content.size,
            fetcher,
            shutdown,
        }),
        Err(error) => {
            fetcher.close();
            Err(error)
        }
    }
}
