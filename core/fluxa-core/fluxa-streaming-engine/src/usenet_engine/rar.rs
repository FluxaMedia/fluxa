use super::UsenetError;
use super::fetch::Fetcher;
use super::file::RemoteFile;

const MAX_BLOCKS: usize = 10_000;
const MAX_NAME: usize = 4096;
const MAX_HEADER: u64 = 1 << 20;

#[derive(Debug, Clone)]
pub struct Entry {
    pub name: String,
    pub data: u64,
    pub packed: u64,
    pub unpacked: u64,
    pub before: bool,
    pub after: bool,
    pub stored: bool,
    pub encrypted: bool,
    pub directory: bool,
}

#[derive(Debug)]
enum Block {
    Main(Option<u64>),
    File(Entry),
    End,
    Encrypted,
    Other,
}

enum Parsed {
    Need(usize),
    Block {
        block: Block,
        header: u64,
        data: u64,
    },
}

pub struct Volume {
    pub rar5: bool,
    pub entries: Vec<Entry>,
}

fn bad(why: &str) -> UsenetError {
    UsenetError::BadArchive(why.to_owned())
}

struct Cursor<'a> {
    bytes: &'a [u8],
}

impl<'a> Cursor<'a> {
    fn take(&mut self, len: usize) -> Result<&'a [u8], UsenetError> {
        let (head, tail) = self
            .bytes
            .split_at_checked(len)
            .ok_or_else(|| bad("truncated header"))?;
        self.bytes = tail;
        Ok(head)
    }

    fn u8(&mut self) -> Result<u8, UsenetError> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, UsenetError> {
        let mut out = [0; 2];
        out.copy_from_slice(self.take(2)?);
        Ok(u16::from_le_bytes(out))
    }

    fn u32(&mut self) -> Result<u32, UsenetError> {
        let mut out = [0; 4];
        out.copy_from_slice(self.take(4)?);
        Ok(u32::from_le_bytes(out))
    }

    fn vint(&mut self) -> Result<u64, UsenetError> {
        let mut value = 0;
        for shift in (0..64).step_by(7) {
            let byte = self.u8()?;
            if shift == 63 && byte & 0x7e != 0 {
                break;
            }
            value |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err(bad("oversized number"))
    }

    fn length(&mut self, limit: usize) -> Result<usize, UsenetError> {
        usize::try_from(self.vint()?)
            .ok()
            .filter(|&len| len <= limit)
            .ok_or_else(|| bad("oversized field"))
    }
}

fn parse_rar4(bytes: &[u8]) -> Result<Parsed, UsenetError> {
    if bytes.len() < 7 {
        return Ok(Parsed::Need(7));
    }
    let size = usize::from(u16::from_le_bytes([bytes[5], bytes[6]]));
    if size < 7 {
        return Err(bad("invalid header size"));
    }
    if bytes.len() < size {
        return Ok(Parsed::Need(size));
    }
    let header = &bytes[..size];
    let mut x = Cursor { bytes: header };
    let crc = x.u16()?;
    if crc32fast::hash(&header[2..]) as u16 != crc {
        return Err(bad("header CRC mismatch"));
    }
    let kind = x.u8()?;
    let flags = x.u16()?;
    x.u16()?;
    let mut data = 0;
    if flags & 0x8000 != 0 {
        data = u64::from(Cursor { bytes: x.bytes }.u32()?);
    }
    let block = match kind {
        0x73 if flags & 0x80 != 0 => Block::Encrypted,
        0x73 => Block::Main(None),
        0x7b => Block::End,
        0x74 => {
            let packed = x.u32()?;
            let unpacked = x.u32()?;
            x.take(1 + 4 + 4 + 1)?;
            let method = x.u8()?;
            let name_len = usize::from(x.u16()?);
            x.u32()?;
            let (mut high_packed, mut high_unpacked) = (0, 0);
            if flags & 0x100 != 0 {
                high_packed = x.u32()?;
                high_unpacked = x.u32()?;
            }
            if name_len > MAX_NAME {
                return Err(bad("oversized name"));
            }
            let name = x.take(name_len)?;
            let name = name.split(|&b| b == 0).next().unwrap_or_default();
            data = u64::from(packed) | u64::from(high_packed) << 32;
            Block::File(Entry {
                name: String::from_utf8_lossy(name).into_owned(),
                data: 0,
                packed: data,
                unpacked: u64::from(unpacked) | u64::from(high_unpacked) << 32,
                before: flags & 1 != 0,
                after: flags & 2 != 0,
                stored: method == 0x30,
                encrypted: flags & 4 != 0,
                directory: flags & 0xe0 == 0xe0,
            })
        }
        _ => Block::Other,
    };
    Ok(Parsed::Block {
        block,
        header: size as u64,
        data,
    })
}

fn parse_rar5(bytes: &[u8]) -> Result<Parsed, UsenetError> {
    let Some(width) = bytes
        .iter()
        .skip(4)
        .take(3)
        .position(|b| b & 0x80 == 0)
        .map(|i| i + 1)
    else {
        return if bytes.len() < 7 {
            Ok(Parsed::Need(7))
        } else {
            Err(bad("invalid header size"))
        };
    };
    let size = Cursor { bytes: &bytes[4..] }.vint()?;
    if size == 0 || size > MAX_HEADER {
        return Err(bad("invalid header size"));
    }
    let total = 4 + width + size as usize;
    if bytes.len() < total {
        return Ok(Parsed::Need(total));
    }
    if crc32fast::hash(&bytes[4..total]) != (Cursor { bytes }).u32()? {
        return Err(bad("header CRC mismatch"));
    }
    let mut x = Cursor {
        bytes: &bytes[4 + width..total],
    };
    let kind = x.vint()?;
    let flags = x.vint()?;
    let extra = if flags & 1 != 0 { x.vint()? } else { 0 };
    let data = if flags & 2 != 0 { x.vint()? } else { 0 };
    let block = match kind {
        1 => {
            let archive = x.vint()?;
            let number = if archive & 2 != 0 { x.vint()? } else { 0 };
            Block::Main(Some(number))
        }
        2 => {
            let file = x.vint()?;
            let unpacked = x.vint()?;
            x.vint()?;
            if file & 8 != 0 {
                return Err(bad("unknown file size"));
            }
            if file & 2 != 0 {
                x.take(4)?;
            }
            if file & 4 != 0 {
                x.take(4)?;
            }
            let compression = x.vint()?;
            x.vint()?;
            let name_len = x.length(MAX_NAME)?;
            let name = String::from_utf8_lossy(x.take(name_len)?).into_owned();
            let records = usize::try_from(extra)
                .ok()
                .and_then(|extra| x.bytes.len().checked_sub(extra))
                .ok_or_else(|| bad("invalid extra area"))?;
            let mut records = Cursor {
                bytes: &x.bytes[records..],
            };
            let mut encrypted = false;
            while !records.bytes.is_empty() {
                let len = records.length(records.bytes.len())?;
                let mut record = Cursor {
                    bytes: records.take(len)?,
                };
                encrypted |= record.vint()? == 1;
            }
            Block::File(Entry {
                name,
                data: 0,
                packed: data,
                unpacked,
                before: flags & 8 != 0,
                after: flags & 16 != 0,
                stored: compression & 0x380 == 0,
                encrypted,
                directory: file & 1 != 0,
            })
        }
        4 => Block::Encrypted,
        5 => Block::End,
        _ => Block::Other,
    };
    Ok(Parsed::Block {
        block,
        header: total as u64,
        data,
    })
}

pub async fn read_volume(
    fetcher: &Fetcher,
    file: &RemoteFile,
    index: usize,
    enough: impl Fn(&Entry) -> bool,
) -> Result<Volume, UsenetError> {
    let size = file.size(fetcher).await?;
    let signature = file.read(fetcher, 0, size.min(8) as usize).await?;
    let (rar5, mut position) = if signature.starts_with(b"Rar!\x1a\x07\x01\x00") {
        (true, 8)
    } else if signature.starts_with(b"Rar!\x1a\x07\x00") {
        (false, 7)
    } else {
        return Err(bad("not a RAR volume"));
    };
    let mut entries = Vec::new();
    let mut blocks = 0;
    while position < size {
        blocks += 1;
        if blocks > MAX_BLOCKS {
            return Err(bad("too many headers"));
        }
        let mut want = 64;
        let (block, header, data) = loop {
            let len = (size - position).min(want as u64) as usize;
            let bytes = file.read(fetcher, position, len).await?;
            let parsed = if rar5 {
                parse_rar5(&bytes)?
            } else {
                parse_rar4(&bytes)?
            };
            match parsed {
                Parsed::Block {
                    block,
                    header,
                    data,
                } => break (block, header, data),
                Parsed::Need(more) if more > len && len as u64 == want as u64 => want = more,
                Parsed::Need(_) => return Err(bad("truncated header")),
            }
        };
        let next = position
            .checked_add(header)
            .and_then(|start| start.checked_add(data))
            .filter(|&next| next <= size)
            .ok_or_else(|| bad("data runs past the volume"))?;
        match block {
            Block::End => break,
            Block::Encrypted => {
                return Err(UsenetError::UnsupportedArchive("encrypted headers"));
            }
            Block::Main(Some(number)) if number != index as u64 => {
                return Err(bad("volumes are out of order"));
            }
            Block::File(mut entry) => {
                entry.data = position + header;
                let stop = entry.after || enough(&entry);
                entries.push(entry);
                if stop {
                    break;
                }
            }
            Block::Main(_) | Block::Other => {}
        }
        position = next;
    }
    Ok(Volume { rar5, entries })
}
