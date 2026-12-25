use quick_xml::events::Event;
use quick_xml::reader::Reader;

use super::UsenetError;

const MAX_BYTES: usize = 64 << 20;
const MAX_SEGMENTS: usize = 500_000;

pub struct NzbSegment {
    pub id: String,
    pub bytes: u64,
}

pub struct NzbFile {
    pub name: String,
    pub segments: Vec<NzbSegment>,
}

impl NzbFile {
    pub fn wire_size(&self) -> u64 {
        self.segments.iter().map(|s| s.bytes).sum()
    }
}

pub struct Nzb {
    pub files: Vec<NzbFile>,
    pub password: Option<String>,
}

fn invalid(why: impl ToString) -> UsenetError {
    UsenetError::InvalidNzb(why.to_string())
}

pub fn parse(data: &[u8]) -> Result<Nzb, UsenetError> {
    if data.len() > MAX_BYTES {
        return Err(invalid("larger than 64 MiB"));
    }
    let text = String::from_utf8_lossy(data);
    let mut reader = Reader::from_str(&text);
    let mut files = Vec::new();
    let mut subject = String::new();
    let mut numbered: Vec<(u32, NzbSegment)> = Vec::new();
    let mut segment: Option<(u32, u64, String)> = None;
    let mut total = 0usize;
    let mut root = false;
    let mut meta: Option<String> = None;
    let mut password = None;
    loop {
        match reader.read_event().map_err(invalid)? {
            Event::Start(start) => match start.local_name().as_ref() {
                b"nzb" => root = true,
                b"meta" => {
                    meta = start
                        .attributes()
                        .flatten()
                        .any(|attr| {
                            attr.key.as_ref() == b"type"
                                && attr.value.eq_ignore_ascii_case(b"password")
                        })
                        .then(String::new);
                }
                b"file" => {
                    numbered.clear();
                    subject.clear();
                    for attr in start.attributes().flatten() {
                        if attr.key.as_ref() == b"subject" {
                            let raw = String::from_utf8_lossy(&attr.value);
                            subject = quick_xml::escape::unescape(&raw)
                                .map_or_else(|_| raw.to_string(), |s| s.into_owned());
                        }
                    }
                }
                b"segment" => {
                    let (mut number, mut bytes) = (0, 0);
                    for attr in start.attributes().flatten() {
                        let value = std::str::from_utf8(&attr.value).unwrap_or_default();
                        match attr.key.as_ref() {
                            b"number" => number = value.parse().unwrap_or(0),
                            b"bytes" => bytes = value.parse().unwrap_or(0),
                            _ => {}
                        }
                    }
                    segment = Some((number, bytes, String::new()));
                }
                _ => {}
            },
            Event::Text(text) => {
                let target = segment.as_mut().map(|(_, _, id)| id).or(meta.as_mut());
                if let Some(target) = target {
                    target.push_str(&text.decode().map_err(invalid)?);
                }
            }
            Event::GeneralRef(entity) => {
                let target = segment.as_mut().map(|(_, _, id)| id).or(meta.as_mut());
                if let Some(target) = target {
                    let name = entity.decode().map_err(invalid)?;
                    let escaped = format!("&{name};");
                    target.push_str(&quick_xml::escape::unescape(&escaped).map_err(invalid)?);
                }
            }
            Event::End(end) => match end.local_name().as_ref() {
                b"meta" => {
                    if let Some(value) = meta.take() {
                        let value = value.trim();
                        if !value.is_empty() && value.len() <= 1024 {
                            password = Some(value.to_owned());
                        }
                    }
                }
                b"segment" => {
                    let Some((number, bytes, id)) = segment.take() else {
                        continue;
                    };
                    let id = id.trim().trim_start_matches('<').trim_end_matches('>');
                    let safe = !id.is_empty()
                        && id.len() <= 998
                        && id
                            .bytes()
                            .all(|b| b.is_ascii_graphic() && b != b'<' && b != b'>');
                    if !safe || bytes == 0 || bytes > 32 << 20 {
                        return Err(invalid("segment with a bad message-id or size"));
                    }
                    total += 1;
                    if total > MAX_SEGMENTS {
                        return Err(invalid("too many segments"));
                    }
                    numbered.push((
                        number,
                        NzbSegment {
                            id: id.to_owned(),
                            bytes,
                        },
                    ));
                }
                b"file" => {
                    numbered.sort_by_key(|(number, _)| *number);
                    let complete = numbered
                        .iter()
                        .enumerate()
                        .all(|(i, (number, _))| *number as usize == i + 1);
                    if complete && !numbered.is_empty() {
                        files.push(NzbFile {
                            name: file_name(&subject),
                            segments: numbered.drain(..).map(|(_, s)| s).collect(),
                        });
                    }
                }
                _ => {}
            },
            Event::Eof => break,
            _ => {}
        }
    }
    if !root {
        return Err(invalid("not an NZB document"));
    }
    if files.is_empty() {
        return Err(invalid("no complete files"));
    }
    Ok(Nzb { files, password })
}

fn file_name(subject: &str) -> String {
    let quoted = subject
        .split_once('"')
        .and_then(|(_, rest)| rest.rsplit_once('"'))
        .map(|(name, _)| name);
    let name = quoted.unwrap_or_else(|| {
        let head = subject.split(" yEnc").next().unwrap_or(subject);
        head.split_whitespace()
            .rev()
            .find(|word| word.contains('.'))
            .unwrap_or(head)
    });
    name.rsplit(['/', '\\'])
        .next()
        .unwrap_or(name)
        .trim()
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segments_are_ordered_by_number_and_incomplete_files_dropped() {
        let nzb = br#"<?xml version="1.0" encoding="iso-8859-1"?>
<!DOCTYPE nzb PUBLIC "-//newzBin//DTD NZB 1.1//EN" "http://www.newzbin.com/DTD/nzb/nzb-1.1.dtd">
<nzb><file subject="[1/2] &quot;Some Movie.mkv&quot; yEnc (1/2)"><segments>
<segment bytes="10" number="2">b&amp;2@x</segment><segment bytes="10" number="1">a@x</segment>
</segments></file><file subject="gap.mkv yEnc"><segments>
<segment bytes="10" number="2">c@x</segment></segments></file></nzb>"#;
        let files = parse(nzb).unwrap().files;
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].name, "Some Movie.mkv");
        assert_eq!(files[0].segments[0].id, "a@x");
        assert_eq!(files[0].segments[1].id, "b&2@x");
    }

    #[test]
    fn message_id_with_line_break_is_refused() {
        let nzb = b"<nzb><file subject=\"a.mkv\"><segments><segment bytes=\"1\" number=\"1\">a\r\nQUIT@x</segment></segments></file></nzb>";
        assert!(parse(nzb).is_err());
    }
}
