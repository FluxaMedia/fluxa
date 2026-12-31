//! Typing by phone: while a text field is open, the TV serves one page in the home network.
//! The field shows its address as a QR code. What the phone sends replaces the field's text.
//!
//! The text may be an account key, so: the address holds a random token that works for one
//! text only, the server listens on the TV's private address alone and ends with the field,
//! after five minutes or after too many wrong requests, and the text is never logged.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::sync::Arc;
use std::time::{Duration, Instant};

const LIFE: Duration = Duration::from_secs(300);
const REQUEST_TIME: Duration = Duration::from_secs(5);
const HEAD_LIMIT: usize = 8 * 1024;
const BODY_LIMIT: usize = 16 * 1024;
const WRONG_LIMIT: u32 = 30;
const TOKEN_LENGTH: usize = 10;
/// Without the ones that look alike: the address may have to be typed.
const LETTERS: &[u8; 31] = b"abcdefghjkmnpqrstuvwxyz23456789";

const PAGE: &str = "<!doctype html><html><head><meta charset=utf-8><title>Fluxa</title>\
<meta name=viewport content='width=device-width,initial-scale=1'><style>\
*{box-sizing:border-box}body{margin:0;padding:24px;font:17px system-ui,sans-serif;background:#0b0c0f;color:#fff}\
textarea{display:block;width:100%;min-height:9em;padding:14px;margin:16px 0;font:18px monospace;\
border:0;border-radius:14px;background:#1c1e24;color:#fff}\
button{width:100%;padding:16px;font:600 18px system-ui;border:0;border-radius:99px;background:#fff;color:#111}\
</style></head><body><h2>Type on the TV</h2><form method=post accept-charset=utf-8>\
<textarea name=t autocapitalize=off autocomplete=off autocorrect=off spellcheck=false autofocus \
placeholder='Paste or type here'></textarea><button>Send to the TV</button></form></body></html>";
const DONE: &str = "<!doctype html><html><head><meta charset=utf-8><title>Fluxa</title>\
<meta name=viewport content='width=device-width,initial-scale=1'></head>\
<body style='background:#0b0c0f;color:#fff;font:20px system-ui;padding:24px'>Sent. Check the TV.</body></html>";

pub struct Page {
    pub url: String,
    text: Receiver<String>,
    closed: Arc<AtomicBool>,
}

impl Page {
    pub fn open() -> Option<Self> {
        Self::open_at(home_address()?)
    }

    fn open_at(address: Ipv4Addr) -> Option<Self> {
        let token = token()?;
        let listener = TcpListener::bind((address, 0)).ok()?;
        listener.set_nonblocking(true).ok()?;
        let host = listener.local_addr().ok()?.to_string();
        let (sender, text) = channel();
        let closed = Arc::new(AtomicBool::new(false));
        let site = Site {
            path: format!("/{token}"),
            host: host.clone(),
        };
        let over = closed.clone();
        std::thread::Builder::new()
            .name("phone-page".to_owned())
            .spawn(move || serve(&listener, &site, &sender, &over))
            .ok()?;
        Some(Self {
            url: format!("http://{host}/{token}"),
            text,
            closed,
        })
    }

    /// What the phone sent. An error once nothing can come any more.
    pub fn text(&self) -> Result<String, TryRecvError> {
        self.text.try_recv()
    }
}

impl Drop for Page {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Release);
    }
}

struct Site {
    path: String,
    host: String,
}

#[derive(Debug, PartialEq)]
enum Answer {
    Page,
    Text(String),
    Wrong,
}

fn serve(
    listener: &TcpListener,
    site: &Site,
    sender: &Sender<String>,
    closed: &AtomicBool,
) {
    let end = Instant::now() + LIFE;
    let mut wrong = 0;
    while !closed.load(Ordering::Acquire) && Instant::now() < end && wrong < WRONG_LIMIT {
        let Ok((mut stream, _)) = listener.accept() else {
            std::thread::sleep(Duration::from_millis(100));
            continue;
        };
        match read_request(&mut stream).map(|(head, body)| site.answer(&head, &body)) {
            Some(Answer::Page) => reply(&mut stream, "200 OK", PAGE),
            Some(Answer::Text(text)) => {
                eprintln!("phone page: {} bytes came", text.len());
                let _ = sender.send(text);
                reply(&mut stream, "200 OK", DONE);
                return;
            }
            _ => {
                wrong += 1;
                reply(&mut stream, "404 Not Found", "");
            }
        }
    }
}

impl Site {
    fn answer(&self, head: &str, body: &[u8]) -> Answer {
        let mut lines = head.split("\r\n");
        let mut request = lines.next().unwrap_or_default().split(' ');
        let (method, path) = (request.next(), request.next());
        let header = |name: &str| header(head, name);
        // Another site's script, or a name that points here, must not reach the page.
        let ours = header("host") == Some(self.host.as_str())
            && header("origin").is_none_or(|origin| {
                origin == "null" || origin.strip_prefix("http://") == Some(self.host.as_str())
            });
        if !ours || path != Some(self.path.as_str()) {
            return Answer::Wrong;
        }
        match method {
            Some("GET") => Answer::Page,
            Some("POST") => form_text(body).map_or(Answer::Wrong, Answer::Text),
            _ => Answer::Wrong,
        }
    }
}

fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.split("\r\n").skip(1).find_map(|line| {
        let (key, value) = line.split_once(':')?;
        key.eq_ignore_ascii_case(name).then(|| value.trim())
    })
}

fn read_request(stream: &mut TcpStream) -> Option<(String, Vec<u8>)> {
    let end = Instant::now() + REQUEST_TIME;
    stream.set_nonblocking(false).ok()?;
    let mut data = Vec::new();
    let mut part = [0; 2048];
    let mut head_end = None;
    loop {
        if head_end.is_none() {
            head_end = data.windows(4).position(|four| four == b"\r\n\r\n");
        }
        if let Some(at) = head_end {
            let head = std::str::from_utf8(&data[..at]).ok()?;
            let length = match header(head, "content-length") {
                Some(length) => length.parse::<usize>().ok().filter(|n| *n <= BODY_LIMIT)?,
                None => 0,
            };
            if data.len() >= at + 4 + length {
                return Some((head.to_owned(), data[at + 4..at + 4 + length].to_vec()));
            }
        } else if data.len() > HEAD_LIMIT {
            return None;
        }
        let left = end.checked_duration_since(Instant::now())?;
        stream.set_read_timeout(Some(left.max(Duration::from_millis(1)))).ok()?;
        match stream.read(&mut part) {
            Ok(count) if count > 0 => data.extend_from_slice(&part[..count]),
            _ => return None,
        }
    }
}

fn reply(stream: &mut TcpStream, status: &str, body: &str) {
    let _ = stream.set_write_timeout(Some(REQUEST_TIME));
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\
         Cache-Control: no-store\r\nReferrer-Policy: same-origin\r\n\
         Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; form-action 'self'\r\n\
         Connection: close\r\n\r\n{body}",
        body.len()
    );
}

/// The field `t` of a sent form, without line breaks and the spaces around it.
fn form_text(body: &[u8]) -> Option<String> {
    let value = body
        .split(|byte| *byte == b'&')
        .find_map(|pair| pair.strip_prefix(b"t="))?;
    let mut bytes = Vec::with_capacity(value.len());
    let mut at = 0;
    while at < value.len() {
        match value[at] {
            b'+' => bytes.push(b' '),
            b'%' => {
                let digits = std::str::from_utf8(value.get(at + 1..at + 3)?).ok()?;
                bytes.push(u8::from_str_radix(digits, 16).ok()?);
                at += 2;
            }
            byte => bytes.push(byte),
        }
        at += 1;
    }
    let text = String::from_utf8(bytes).ok()?;
    let text: String = text.trim().chars().filter(|c| !c.is_control()).collect();
    (!text.is_empty()).then_some(text)
}

fn token() -> Option<String> {
    let mut random = [0; TOKEN_LENGTH * 4];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut file| file.read_exact(&mut random))
        .ok()?;
    let token: String = random
        .iter()
        // 248 = 8 x 31: every letter is equally likely.
        .filter(|byte| **byte < 248)
        .take(TOKEN_LENGTH)
        .map(|byte| LETTERS[usize::from(*byte) % LETTERS.len()] as char)
        .collect();
    (token.len() == TOKEN_LENGTH).then_some(token)
}

/// The address the TV uses in the home network. Connecting a UDP socket only picks the
/// route, nothing is sent (192.0.2.1 is set aside for documentation).
fn home_address() -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    match socket.local_addr().ok()? {
        SocketAddr::V4(address) if address.ip().is_private() => Some(*address.ip()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(page: &Page, request: &str) -> String {
        let address = page.url["http://".len()..].split('/').next().unwrap();
        let mut stream = TcpStream::connect(address).unwrap();
        stream.write_all(request.as_bytes()).unwrap();
        let mut answer = String::new();
        let _ = stream.read_to_string(&mut answer);
        answer
    }

    fn parts(page: &Page) -> (String, String) {
        let (host, token) = page.url["http://".len()..].split_once('/').unwrap();
        (host.to_owned(), token.to_owned())
    }

    fn post(host: &str, token: &str, extra: &str, body: &str) -> String {
        format!(
            "POST /{token} HTTP/1.1\r\nHost: {host}\r\n{extra}Content-Length: {}\r\n\r\n{body}",
            body.len()
        )
    }

    #[test]
    fn a_phone_sends_one_text_and_the_page_is_gone() {
        let page = Page::open_at(Ipv4Addr::LOCALHOST).unwrap();
        let (host, token) = parts(&page);
        let shown = ask(&page, &format!("GET /{token} HTTP/1.1\r\nHost: {host}\r\n\r\n"));
        assert!(shown.starts_with("HTTP/1.1 200") && shown.contains("<textarea"));
        assert_eq!(page.text(), Err(TryRecvError::Empty));
        let sent = ask(&page, &post(&host, &token, "", "t=+k%C3%A9y-1%2B2%0D%0A"));
        assert!(sent.starts_with("HTTP/1.1 200"));
        assert_eq!(page.text().as_deref(), Ok("kéy-1+2"));
        std::thread::sleep(Duration::from_millis(150));
        assert!(TcpStream::connect(&host).is_err());
    }

    #[test]
    fn strangers_get_nothing() {
        let page = Page::open_at(Ipv4Addr::LOCALHOST).unwrap();
        let (host, token) = parts(&page);
        for request in [
            format!("GET / HTTP/1.1\r\nHost: {host}\r\n\r\n"),
            format!("GET /{token} HTTP/1.1\r\nHost: evil.example\r\n\r\n"),
            format!("GET /{token} HTTP/1.1\r\n\r\n"),
            post(&host, "wrong", "", "t=x"),
            post(&host, &token, "Origin: http://evil.example\r\n", "t=x"),
            post(&host, &token, "", "t="),
            post(&host, &token, "", "t=%zz"),
            post(&host, &token, "", "other=x"),
            format!("POST /{token} HTTP/1.1\r\nHost: {host}\r\nContent-Length: 99999999\r\n\r\n"),
            format!("POST /{token} HTTP/1.1\r\nHost: {host}\r\nContent-Length: -1\r\n\r\n"),
        ] {
            let answer = ask(&page, &request);
            assert!(!answer.starts_with("HTTP/1.1 200"), "{request}");
        }
        assert_eq!(page.text(), Err(TryRecvError::Empty));
    }

    #[test]
    fn guessing_ends_the_page() {
        let page = Page::open_at(Ipv4Addr::LOCALHOST).unwrap();
        let (host, _) = parts(&page);
        for _ in 0..WRONG_LIMIT {
            ask(&page, &format!("GET /x HTTP/1.1\r\nHost: {host}\r\n\r\n"));
        }
        std::thread::sleep(Duration::from_millis(150));
        assert!(TcpStream::connect(&host).is_err());
    }

    #[test]
    fn a_closed_field_closes_its_page() {
        let page = Page::open_at(Ipv4Addr::LOCALHOST).unwrap();
        let (host, _) = parts(&page);
        drop(page);
        std::thread::sleep(Duration::from_millis(300));
        assert!(TcpStream::connect(&host).is_err());
    }
}
