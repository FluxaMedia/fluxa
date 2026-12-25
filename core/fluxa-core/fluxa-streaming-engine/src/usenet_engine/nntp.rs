use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_rustls::rustls::pki_types::ServerName;
use tokio_rustls::rustls::{ClientConfig, RootCertStore};

use super::yenc::{Decoder, Part};
use super::{NntpServer, UsenetError};

const TIMEOUT: Duration = Duration::from_secs(30);
const MAX_LINE: usize = 1 << 16;

trait Socket: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Socket for T {}

pub struct Connection {
    stream: BufReader<Box<dyn Socket>>,
    line: Vec<u8>,
}

pub enum Body {
    Part(Result<Part, UsenetError>),
    Missing,
    Abandoned,
}

fn lost(why: impl ToString) -> UsenetError {
    UsenetError::Connection(why.to_string())
}

pub fn tls_config(server: &NntpServer) -> Result<Arc<ClientConfig>, UsenetError> {
    let roots = server.roots.clone().unwrap_or_else(|| {
        let mut roots = RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        Arc::new(roots)
    });
    let provider = Arc::new(tokio_rustls::rustls::crypto::aws_lc_rs::default_provider());
    let config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(lost)?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(Arc::new(config))
}

impl Connection {
    pub async fn open(server: &NntpServer, tls: Arc<ClientConfig>) -> Result<Self, UsenetError> {
        tokio::time::timeout(TIMEOUT, Self::handshake(server, tls))
            .await
            .map_err(|_| lost("timed out while connecting"))?
    }

    async fn handshake(server: &NntpServer, tls: Arc<ClientConfig>) -> Result<Self, UsenetError> {
        let tcp = TcpStream::connect((server.host.as_str(), server.port))
            .await
            .map_err(lost)?;
        tcp.set_nodelay(true).map_err(lost)?;
        let socket: Box<dyn Socket> = if server.tls {
            let name = ServerName::try_from(server.host.clone()).map_err(lost)?;
            Box::new(
                TlsConnector::from(tls)
                    .connect(name, tcp)
                    .await
                    .map_err(lost)?,
            )
        } else {
            Box::new(tcp)
        };
        let mut connection = Self {
            stream: BufReader::with_capacity(64 << 10, socket),
            line: Vec::new(),
        };
        match connection.status().await? {
            200 | 201 => {}
            400 | 502 => return Err(UsenetError::TooManyConnections),
            code => return Err(lost(format!("greeting {code}"))),
        }
        if !server.username.is_empty() {
            connection
                .send(&format!("AUTHINFO USER {}\r\n", server.username))
                .await?;
            let mut code = connection.status().await?;
            if code == 381 {
                connection
                    .send(&format!("AUTHINFO PASS {}\r\n", server.password))
                    .await?;
                code = connection.status().await?;
            }
            match code {
                281 => {}
                400 | 502 => return Err(UsenetError::TooManyConnections),
                _ => return Err(UsenetError::Authentication),
            }
        }
        Ok(connection)
    }

    pub async fn send(&mut self, commands: &str) -> Result<(), UsenetError> {
        let write = async {
            self.stream.write_all(commands.as_bytes()).await?;
            self.stream.flush().await
        };
        tokio::time::timeout(TIMEOUT, write)
            .await
            .map_err(|_| lost("timed out while sending"))?
            .map_err(lost)
    }

    async fn read_line(&mut self) -> Result<(), UsenetError> {
        self.line.clear();
        loop {
            let chunk = tokio::time::timeout(TIMEOUT, self.stream.fill_buf())
                .await
                .map_err(|_| lost("timed out while reading"))?
                .map_err(lost)?;
            if chunk.is_empty() {
                return Err(lost("closed by the provider"));
            }
            let end = memchr::memchr(b'\n', chunk);
            let taken = end.map_or(chunk.len(), |i| i + 1);
            self.line.extend_from_slice(&chunk[..taken]);
            self.stream.consume(taken);
            if self.line.len() > MAX_LINE {
                return Err(lost("oversized line"));
            }
            if end.is_some() {
                while matches!(self.line.last(), Some(b'\n' | b'\r')) {
                    self.line.pop();
                }
                return Ok(());
            }
        }
    }

    async fn status(&mut self) -> Result<u16, UsenetError> {
        self.read_line().await?;
        self.line
            .get(..3)
            .and_then(|code| std::str::from_utf8(code).ok())
            .and_then(|code| code.parse().ok())
            .ok_or_else(|| lost("malformed reply"))
    }

    pub async fn body(&mut self, mut unwanted: impl FnMut() -> bool) -> Result<Body, UsenetError> {
        match self.status().await? {
            222 => {}
            420 | 423 | 430 => return Ok(Body::Missing),
            480 => return Err(UsenetError::Authentication),
            code => return Err(lost(format!("BODY replied {code}"))),
        }
        let mut decoder = Decoder::default();
        let mut failure = None;
        let mut lines = 0u32;
        loop {
            self.read_line().await?;
            let line = match self.line.as_slice() {
                b"." => break,
                [b'.', rest @ ..] => rest,
                line => line,
            };
            if failure.is_none() {
                failure = decoder.line(line).err();
            }
            lines += 1;
            if lines.is_multiple_of(256) && unwanted() {
                return Ok(Body::Abandoned);
            }
        }
        Ok(Body::Part(match failure {
            Some(error) => Err(error),
            None => decoder.into_part(),
        }))
    }
}
