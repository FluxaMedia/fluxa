#![allow(dead_code)]

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;

pub const USER: &str = "reader";
pub const PASSWORD: &str = "secret pass";

#[derive(Default)]
pub struct Post {
    pub articles: HashMap<String, Vec<u8>>,
    pub nzb: String,
}

pub fn payload(len: usize, seed: u64) -> Vec<u8> {
    let mut state = seed | 1;
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 24) as u8
        })
        .collect()
}

fn yenc(data: &[u8], name: &str, total: usize, begin: usize, part: usize, parts: usize) -> Vec<u8> {
    let mut out =
        format!("=ybegin part={part} total={parts} line=128 size={total} name={name}\r\n")
            .into_bytes();
    out.extend(format!("=ypart begin={} end={}\r\n", begin + 1, begin + data.len()).into_bytes());
    let mut column = 0;
    for &byte in data {
        let mut encoded = byte.wrapping_add(42);
        if matches!(encoded, 0 | b'\n' | b'\r' | b'=') || (column == 0 && encoded == b'\t') {
            out.push(b'=');
            encoded = encoded.wrapping_add(64);
            column += 1;
        }
        if column == 0 && encoded == b'.' {
            out.push(b'.');
        }
        out.push(encoded);
        column += 1;
        if column >= 128 {
            out.extend(b"\r\n");
            column = 0;
        }
    }
    if column > 0 {
        out.extend(b"\r\n");
    }
    out.extend(
        format!(
            "=yend size={} part={part} pcrc32={:08x}\r\n",
            data.len(),
            crc32fast::hash(data)
        )
        .into_bytes(),
    );
    out
}

pub fn post(files: &[(String, Vec<u8>)], article_size: usize) -> Post {
    let mut post = Post {
        nzb: "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<nzb xmlns=\"http://www.newzbin.com/DTD/2003/nzb\">\n".into(),
        ..Post::default()
    };
    for (index, (name, data)) in files.iter().enumerate() {
        post.nzb.push_str(&format!(
            "<file subject=\"[{}/{}] &quot;{name}&quot; yEnc (1/1)\"><segments>\n",
            index + 1,
            files.len()
        ));
        let parts = data.len().div_ceil(article_size);
        for (i, chunk) in data.chunks(article_size).enumerate() {
            let id = format!("file{index}.part{i}@mock.invalid");
            let body = yenc(chunk, name, data.len(), i * article_size, i + 1, parts);
            post.nzb.push_str(&format!(
                "<segment bytes=\"{}\" number=\"{}\">{id}</segment>\n",
                body.len(),
                i + 1
            ));
            post.articles.insert(id, body);
        }
        post.nzb.push_str("</segments></file>\n");
    }
    post.nzb.push_str("</nzb>\n");
    post
}

fn vint(mut value: u64) -> Vec<u8> {
    let mut out = Vec::new();
    while value >= 0x80 {
        out.push(value as u8 | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
    out
}

fn rar5_header(fields: &[u8]) -> Vec<u8> {
    let mut body = vint(fields.len() as u64);
    body.extend(fields);
    let mut out = crc32fast::hash(&body).to_le_bytes().to_vec();
    out.extend(body);
    out
}

fn rar5_volume(name: &str, data: &[u8], unpacked: usize, number: usize, after: bool) -> Vec<u8> {
    let mut out = b"Rar!\x1a\x07\x01\x00".to_vec();
    let mut main = vec![1, 0];
    if number == 0 {
        main.extend(vint(1));
    } else {
        main.extend(vint(3));
        main.extend(vint(number as u64));
    }
    out.extend(rar5_header(&main));
    let flags = 2 | if number > 0 { 8 } else { 0 } | if after { 16 } else { 0 };
    let mut file = vec![2];
    file.extend(vint(flags));
    file.extend(vint(data.len() as u64));
    file.extend(vint(0));
    file.extend(vint(unpacked as u64));
    file.extend([0, 0, 1]);
    file.extend(vint(name.len() as u64));
    file.extend(name.as_bytes());
    out.extend(rar5_header(&file));
    out.extend(data);
    let end = [5, 0, u8::from(after)];
    out.extend(rar5_header(&end));
    out
}

fn rar4_header(kind: u8, flags: u16, fields: &[u8]) -> Vec<u8> {
    let mut body = vec![kind];
    body.extend(flags.to_le_bytes());
    body.extend((7 + fields.len() as u16).to_le_bytes());
    body.extend(fields);
    let mut out = (crc32fast::hash(&body) as u16).to_le_bytes().to_vec();
    out.extend(body);
    out
}

fn rar4_volume(name: &str, data: &[u8], whole: &[u8], number: usize, after: bool) -> Vec<u8> {
    let crc = crc32fast::hash(if after { data } else { whole });
    let mut out = b"Rar!\x1a\x07\x00".to_vec();
    let first = if number == 0 { 0x0100 } else { 0 };
    out.extend(rar4_header(0x73, 0x0001 | first, &[0; 6]));
    let flags = 0x8000 | u16::from(number > 0) | if after { 2 } else { 0 };
    let mut file = (data.len() as u32).to_le_bytes().to_vec();
    file.extend((whole.len() as u32).to_le_bytes());
    file.push(3);
    file.extend(crc.to_le_bytes());
    file.extend(0x5a21_0000u32.to_le_bytes());
    file.extend([29, 0x30]);
    file.extend((name.len() as u16).to_le_bytes());
    file.extend(0o644u32.to_le_bytes());
    file.extend(name.as_bytes());
    out.extend(rar4_header(0x74, flags, &file));
    out.extend(data);
    out.extend(rar4_header(0x7b, 0x4000 | u16::from(after), &[]));
    out
}

pub enum Rar {
    Rar4,
    Rar5,
}

fn rar_chunks(format: &Rar, data: &[u8], per_volume: usize) -> Vec<Vec<u8>> {
    let mut chunks = Vec::new();
    let mut rest = data;
    while !rest.is_empty() {
        let widening = match format {
            Rar::Rar5 => vint(chunks.len() as u64).len() - 1,
            Rar::Rar4 => 0,
        };
        let (chunk, tail) = rest.split_at(rest.len().min(per_volume - widening));
        chunks.push(chunk.to_vec());
        rest = tail;
    }
    chunks
}

pub fn rar_of_volumes(inner: &[(String, Vec<u8>)], per_volume: usize) -> Vec<(String, Vec<u8>)> {
    let mut volumes: Vec<Vec<u8>> = Vec::new();
    let mut room = 0;
    for (name, data) in inner {
        let mut written = 0;
        while written < data.len() {
            if room == 0 {
                let mut volume = b"Rar!\x1a\x07\x01\x00".to_vec();
                let mut main = vec![1, 0];
                if volumes.is_empty() {
                    main.extend(vint(1));
                } else {
                    main.extend(vint(3));
                    main.extend(vint(volumes.len() as u64));
                }
                volume.extend(rar5_header(&main));
                volumes.push(volume);
                room = per_volume;
            }
            let take = room.min(data.len() - written);
            let flags = 2
                | if written > 0 { 8 } else { 0 }
                | if written + take < data.len() { 16 } else { 0 };
            let mut file = vec![2];
            file.extend(vint(flags));
            file.extend(vint(take as u64));
            file.extend(vint(0));
            file.extend(vint(data.len() as u64));
            file.extend([0, 0, 1]);
            file.extend(vint(name.len() as u64));
            file.extend(name.as_bytes());
            let volume = volumes.last_mut().unwrap();
            volume.extend(rar5_header(&file));
            volume.extend(&data[written..written + take]);
            written += take;
            room -= take;
        }
    }
    volumes
        .into_iter()
        .enumerate()
        .map(|(i, mut volume)| {
            volume.extend(rar5_header(&[5, 0, 0]));
            (format!("outer.part{:02}.rar", i + 1), volume)
        })
        .collect()
}

pub enum Forged {
    Rar4Header(u8, u16, Vec<u8>),
    Rar5Header(Vec<u8>),
}

pub fn forged_volume(forged: Forged) -> Vec<u8> {
    match forged {
        Forged::Rar4Header(kind, flags, body) => {
            let mut header = vec![kind];
            header.extend(flags.to_le_bytes());
            header.extend((7 + body.len() as u16).to_le_bytes());
            header.extend(body);
            let mut out = b"Rar!\x1a\x07\x00".to_vec();
            out.extend((crc32fast::hash(&header) as u16).to_le_bytes());
            out.extend(header);
            out
        }
        Forged::Rar5Header(body) => {
            let mut sized = vint(body.len() as u64);
            sized.extend(body);
            let mut out = b"Rar!\x1a\x07\x01\x00".to_vec();
            out.extend(crc32fast::hash(&sized).to_le_bytes());
            out.extend(sized);
            out
        }
    }
}

pub fn rar5_file_header(data: u64, unpacked: u64, name_len: u64) -> Vec<u8> {
    let mut body = Vec::new();
    for value in [2, 2, data, 0, unpacked, 0, 0, 1, name_len] {
        body.extend(vint(value));
    }
    body.extend(b"a.mkv");
    body
}

pub fn rar_set(format: Rar, inner: &str, data: &[u8], per_volume: usize) -> Vec<(String, Vec<u8>)> {
    let chunks = rar_chunks(&format, data, per_volume);
    let count = chunks.len();
    chunks
        .iter()
        .enumerate()
        .map(|(i, chunk)| {
            let after = i + 1 < count;
            match format {
                Rar::Rar5 => (
                    format!("sample-set.part{:03}.rar", i + 1),
                    rar5_volume(inner, chunk, data.len(), i, after),
                ),
                Rar::Rar4 => (
                    match i {
                        0 => "sample-set.rar".to_owned(),
                        _ => format!(
                            "sample-set.{}{:02}",
                            (b'r' + ((i - 1) / 100) as u8) as char,
                            (i - 1) % 100
                        ),
                    },
                    rar4_volume(inner, chunk, data, i, after),
                ),
            }
        })
        .collect()
}

#[derive(Default)]
pub struct Counters {
    pub open: AtomicUsize,
    pub peak: AtomicUsize,
    pub bodies: AtomicUsize,
    pub pipelined: AtomicUsize,
}

pub struct Mock {
    pub port: u16,
    pub counters: Arc<Counters>,
}

#[derive(Clone, Copy, Default)]
pub enum Refusal {
    #[default]
    Greeting502,
    Greeting400,
    Login481,
}

#[derive(Clone, Copy)]
pub enum Flood {
    Line,
    Body,
}

#[derive(Clone, Default)]
pub struct Behaviour {
    pub delay: Duration,
    pub bytes_per_second: Option<u64>,
    pub tls: Option<TlsAcceptor>,
    pub max_connections: Option<usize>,
    pub refusal: Refusal,
    pub drop_after: Option<usize>,
    pub corrupt: Option<Arc<AtomicUsize>>,
    pub stall: Option<Arc<AtomicUsize>>,
    pub missing_reply: Option<&'static str>,
    pub flood: Option<Flood>,
}

#[derive(Default)]
struct Link(tokio::sync::Mutex<Option<tokio::time::Instant>>);

impl Link {
    async fn carry(&self, bytes: usize, per_second: u64) {
        let done = {
            let mut free = self.0.lock().await;
            let now = tokio::time::Instant::now();
            let start = free.map_or(now, |at| at.max(now));
            let done = start + Duration::from_secs_f64(bytes as f64 / per_second as f64);
            *free = Some(done);
            done
        };
        tokio::time::sleep_until(done).await;
    }
}

pub async fn serve(articles: HashMap<String, Vec<u8>>, behaviour: Behaviour, port: u16) -> Mock {
    let listener = TcpListener::bind(("127.0.0.1", port)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let counters = Arc::new(Counters::default());
    let shared = counters.clone();
    let articles = Arc::new(articles);
    let link = Arc::new(Link::default());
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            let (articles, counters, behaviour, link) = (
                articles.clone(),
                shared.clone(),
                behaviour.clone(),
                link.clone(),
            );
            tokio::spawn(async move {
                let open = counters.open.fetch_add(1, Ordering::SeqCst) + 1;
                let refused = behaviour.max_connections.is_some_and(|max| open > max);
                if !refused {
                    counters.peak.fetch_max(open, Ordering::SeqCst);
                }
                match behaviour.tls.clone() {
                    Some(tls) => {
                        if let Ok(stream) = tls.accept(socket).await {
                            session(stream, &articles, &counters, &behaviour, &link, refused).await;
                        }
                    }
                    None => session(socket, &articles, &counters, &behaviour, &link, refused).await,
                }
                counters.open.fetch_sub(1, Ordering::SeqCst);
            });
        }
    });
    Mock { port, counters }
}

async fn session(
    socket: impl AsyncRead + AsyncWrite + Unpin,
    articles: &HashMap<String, Vec<u8>>,
    counters: &Counters,
    behaviour: &Behaviour,
    link: &Link,
    refused: bool,
) {
    let mut stream = BufReader::new(socket);
    let greeting: &[u8] = match behaviour.refusal {
        Refusal::Greeting502 if refused => b"502 too many connections\r\n",
        Refusal::Greeting400 if refused => b"400 go away\r\n",
        _ => b"200 ready\r\n",
    };
    if stream.write_all(greeting).await.is_err() || stream.flush().await.is_err() {
        return;
    }
    if refused && !matches!(behaviour.refusal, Refusal::Login481) {
        return;
    }
    let mut served = 0;
    let mut authenticated = false;
    let mut line = String::new();
    loop {
        line.clear();
        if stream.read_line(&mut line).await.unwrap_or(0) == 0 {
            return;
        }
        let command = line.trim_end_matches(['\r', '\n']);
        let mut reply = Vec::new();
        if command.strip_prefix("AUTHINFO USER ") == Some(USER) {
            reply.extend(b"381 password required\r\n");
        } else if command.starts_with("AUTHINFO PASS ") && refused {
            reply.extend(b"481 Too many connections for your account\r\n");
        } else if let Some(password) = command.strip_prefix("AUTHINFO PASS ") {
            authenticated = password == PASSWORD;
            reply.extend(if authenticated {
                b"281 ok\r\n".as_slice()
            } else {
                b"481 denied\r\n"
            });
        } else if let Some(id) = command.strip_prefix("ARTICLE ") {
            counters.bodies.fetch_add(1, Ordering::SeqCst);
            if !stream.buffer().is_empty() {
                counters.pipelined.fetch_add(1, Ordering::SeqCst);
            }
            if behaviour.drop_after.is_some_and(|limit| served >= limit) {
                return;
            }
            served += 1;
            let silent = behaviour.stall.as_ref().is_some_and(|left| {
                left.try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
                    .is_ok()
            });
            if silent {
                return std::future::pending().await;
            }
            tokio::time::sleep(behaviour.delay).await;
            match articles.get(id.trim_matches(['<', '>'])) {
                _ if !authenticated => reply.extend(b"480 authentication required\r\n"),
                Some(_) if behaviour.flood.is_some() => {
                    reply.extend(b"220 article follows\r\n");
                    match behaviour.flood {
                        Some(Flood::Line) => reply.resize(3 << 20, b'x'),
                        _ => reply.extend(b"xxxxxxxxxxxxxxx\r\n".repeat(2 << 20)),
                    }
                }
                Some(body) => {
                    reply.extend(b"220 article follows\r\nSubject: fixture\r\n\r\n");
                    let start = reply.len();
                    reply.extend(body);
                    let damage = behaviour.corrupt.as_ref().is_some_and(|left| {
                        left.try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
                            .is_ok()
                    });
                    if damage {
                        let data = body.windows(2).position(|w| w == b"\r\n").unwrap_or(0);
                        let data = start + data + 2;
                        let data = data
                            + reply[data..]
                                .windows(2)
                                .position(|w| w == b"\r\n")
                                .unwrap_or(0);
                        reply[data + 2] ^= 1;
                    }
                    reply.extend(b".\r\n");
                }
                None => reply.extend(
                    behaviour
                        .missing_reply
                        .unwrap_or("430 no such article\r\n")
                        .as_bytes(),
                ),
            }
        } else {
            reply.extend(b"500 unknown command\r\n");
        }
        if let Some(per_second) = behaviour.bytes_per_second {
            link.carry(reply.len(), per_second).await;
        }
        if stream.write_all(&reply).await.is_err() || stream.flush().await.is_err() {
            return;
        }
    }
}
