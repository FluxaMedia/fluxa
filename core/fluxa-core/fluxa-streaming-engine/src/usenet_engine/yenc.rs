use super::UsenetError;

pub struct Part {
    pub file_size: u64,
    pub begin: u64,
    pub data: Vec<u8>,
}

fn bad(why: &str) -> UsenetError {
    UsenetError::BadArticle(why.to_owned())
}

fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    line.split_ascii_whitespace()
        .find_map(|word| word.strip_prefix(key)?.strip_prefix('='))
}

fn number(line: &str, key: &str) -> Option<u64> {
    field(line, key)?.parse().ok()
}

#[derive(Default)]
pub struct Decoder {
    file_size: Option<u64>,
    multipart: bool,
    range: Option<(u64, u64)>,
    data: Vec<u8>,
    ended: bool,
}

impl Decoder {
    pub fn line(&mut self, line: &[u8]) -> Result<(), UsenetError> {
        if self.ended {
            return Ok(());
        }
        if line.starts_with(b"=y") {
            let text = String::from_utf8_lossy(line);
            if text.starts_with("=ybegin ") {
                let head = text.split(" name=").next().unwrap_or_default();
                self.file_size = number(head, "size");
                self.multipart = number(head, "part").is_some();
                return Ok(());
            }
            if text.starts_with("=ypart ") {
                self.range = number(&text, "begin").zip(number(&text, "end"));
                return Ok(());
            }
            if text.starts_with("=yend ") {
                return self.finish(&text);
            }
        }
        if self.file_size.is_none() {
            return Ok(());
        }
        let mut escaped = false;
        for &byte in line {
            if escaped {
                self.data.push(byte.wrapping_sub(106));
                escaped = false;
            } else if byte == b'=' {
                escaped = true;
            } else {
                self.data.push(byte.wrapping_sub(42));
            }
        }
        if self.data.len() > 16 << 20 {
            return Err(bad("larger than 16 MiB"));
        }
        Ok(())
    }

    fn finish(&mut self, trailer: &str) -> Result<(), UsenetError> {
        let key = if self.multipart { "pcrc32" } else { "crc32" };
        if let Some(crc) = field(trailer, key).and_then(|v| u32::from_str_radix(v, 16).ok())
            && crc32fast::hash(&self.data) != crc
        {
            return Err(bad("CRC mismatch"));
        }
        if number(trailer, "size") != Some(self.data.len() as u64) {
            return Err(bad("size mismatch"));
        }
        self.ended = true;
        Ok(())
    }

    pub fn into_part(self) -> Result<Part, UsenetError> {
        let file_size = self.file_size.ok_or_else(|| bad("not yEnc"))?;
        if !self.ended {
            return Err(bad("truncated"));
        }
        let len = self.data.len() as u64;
        let begin = match self.range {
            Some((begin, end)) if begin >= 1 && end.checked_sub(begin - 1) == Some(len) => {
                begin - 1
            }
            None if !self.multipart && len == file_size => 0,
            _ => return Err(bad("inconsistent part range")),
        };
        if len == 0 || begin > file_size || len > file_size - begin {
            return Err(bad("part outside the file"));
        }
        Ok(Part {
            file_size,
            begin,
            data: self.data,
        })
    }
}
