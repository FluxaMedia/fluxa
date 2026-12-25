use std::sync::Arc;

use super::UsenetError;
use super::crypt::{Key, Keyring, Recipe};
use super::data::Data;
use super::fetch::Fetcher;

const MAX_BLOCKS: usize = 10_000;
const MAX_NAME: usize = 4096;
const MAX_HEADER: u64 = 1 << 20;

#[derive(Clone)]
pub struct Crypt {
    pub recipe: Recipe,
    pub iv: Option<[u8; 16]>,
    pub check: Option<[u8; 8]>,
}

#[derive(Clone)]
pub struct Entry {
    pub name: String,
    pub data: u64,
    pub packed: u64,
    pub unpacked: u64,
    pub before: bool,
    pub after: bool,
    pub stored: bool,
    pub crypt: Option<Crypt>,
    pub directory: bool,
}

enum Block {
    Main(Option<u64>),
    File(Entry),
    End,
    Headers(Option<Crypt>),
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

pub struct Listing {
    pub rar5: bool,
    pub sealed: bool,
    pub entries: Vec<Entry>,
}

pub struct Volume {
    pub data: Arc<Data>,
    pub keys: Arc<Keyring>,
    pub index: usize,
    pub offset: u64,
    pub len: u64,
}

impl Volume {
    pub async fn verify(&self, fetcher: &Fetcher) -> Result<(), UsenetError> {
        let header =
            read_volume(fetcher, &self.keys, &self.data, Some(self.index), |_| true).await?;
        let matches = header
            .entries
            .first()
            .is_some_and(|e| e.data == self.offset && e.packed == self.len);
        if !matches {
            return Err(bad("a volume does not match the predicted layout"));
        }
        Ok(())
    }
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
        0x73 if flags & 0x80 != 0 => Block::Headers(None),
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
            let crypt = if flags & 4 != 0 {
                if flags & 0x400 == 0 {
                    return Err(UsenetError::UnsupportedArchive("old RAR encryption"));
                }
                let mut salt = [0; 8];
                salt.copy_from_slice(x.take(8)?);
                Some(Crypt {
                    recipe: Recipe::Rar4 { salt },
                    iv: None,
                    check: None,
                })
            } else {
                None
            };
            data = u64::from(packed) | u64::from(high_packed) << 32;
            Block::File(Entry {
                name: String::from_utf8_lossy(name).into_owned(),
                data: 0,
                packed: data,
                unpacked: u64::from(unpacked) | u64::from(high_unpacked) << 32,
                before: flags & 1 != 0,
                after: flags & 2 != 0,
                stored: method == 0x30,
                crypt,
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

fn rar5_crypt(x: &mut Cursor, has_iv: bool) -> Result<Crypt, UsenetError> {
    if x.vint()? != 0 {
        return Err(UsenetError::UnsupportedArchive("unknown RAR encryption"));
    }
    let flags = x.vint()?;
    let kdf = x.u8()?;
    let mut salt = [0; 16];
    salt.copy_from_slice(x.take(16)?);
    let mut iv = None;
    if has_iv {
        let mut bytes = [0; 16];
        bytes.copy_from_slice(x.take(16)?);
        iv = Some(bytes);
    }
    let mut check = None;
    if flags & 1 != 0 {
        let mut bytes = [0; 8];
        bytes.copy_from_slice(x.take(8)?);
        x.take(4)?;
        check = Some(bytes);
    }
    Ok(Crypt {
        recipe: Recipe::Rar5 { salt, kdf },
        iv,
        check,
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
            let mut crypt = None;
            while !records.bytes.is_empty() {
                let len = records.length(records.bytes.len())?;
                let mut record = Cursor {
                    bytes: records.take(len)?,
                };
                if record.vint()? == 1 {
                    crypt = Some(rar5_crypt(&mut record, true)?);
                }
            }
            Block::File(Entry {
                name,
                data: 0,
                packed: data,
                unpacked,
                before: flags & 8 != 0,
                after: flags & 16 != 0,
                stored: compression & 0x380 == 0,
                crypt,
                directory: file & 1 != 0,
            })
        }
        4 => Block::Headers(Some(rar5_crypt(&mut x, false)?)),
        5 => Block::End,
        _ => Block::Other,
    };
    Ok(Parsed::Block {
        block,
        header: total as u64,
        data,
    })
}

enum Sealing {
    Open,
    Rar4,
    Rar5(Key),
}

async fn header_bytes(
    fetcher: &Fetcher,
    keys: &Keyring,
    data: &Data,
    sealing: &Sealing,
    position: u64,
    size: u64,
    want: usize,
) -> Result<(Vec<u8>, u64), UsenetError> {
    let clamp = |from: u64, len: usize| (size - from.min(size)).min(len as u64) as usize;
    let (prefix, mut key) = match sealing {
        Sealing::Open => {
            let len = clamp(position, want);
            return Ok((data.read(fetcher, position, len).await?, 0));
        }
        Sealing::Rar4 => {
            let mut salt = [0; 8];
            if clamp(position, 8) < 8 {
                return Err(bad("truncated header"));
            }
            salt.copy_from_slice(&data.read(fetcher, position, 8).await?);
            (8, keys.key(Recipe::Rar4 { salt }, None, None).await?)
        }
        Sealing::Rar5(key) => (16, key.clone()),
    };
    if prefix == 16 {
        if clamp(position, 16) < 16 {
            return Err(bad("truncated header"));
        }
        key.iv
            .copy_from_slice(&data.read(fetcher, position, 16).await?);
    }
    let from = position + prefix;
    let len = clamp(from, want.next_multiple_of(16)) / 16 * 16;
    let mut bytes = data.read(fetcher, from, len).await?;
    key.cipher.cbc(key.iv, &mut bytes);
    Ok((bytes, prefix))
}

pub async fn read_volume(
    fetcher: &Fetcher,
    keys: &Keyring,
    data: &Data,
    index: Option<usize>,
    mut enough: impl FnMut(&Entry) -> bool,
) -> Result<Listing, UsenetError> {
    let size = data.len(fetcher).await?;
    let signature = data.read(fetcher, 0, size.min(8) as usize).await?;
    let (rar5, mut position) = if signature.starts_with(b"Rar!\x1a\x07\x01\x00") {
        (true, 8)
    } else if signature.starts_with(b"Rar!\x1a\x07\x00") {
        (false, 7)
    } else {
        return Err(bad("not a RAR volume"));
    };
    let mut entries = Vec::new();
    let mut blocks = 0;
    let mut sealing = Sealing::Open;
    while position < size {
        blocks += 1;
        if blocks > MAX_BLOCKS {
            return Err(bad("too many headers"));
        }
        let sealed = !matches!(sealing, Sealing::Open);
        let wrong = |error| match error {
            UsenetError::BadArchive(_) if sealed => UsenetError::Password,
            other => other,
        };
        let mut want = 64;
        let (block, header, stored, prefix) = loop {
            let (bytes, prefix) =
                header_bytes(fetcher, keys, data, &sealing, position, size, want).await?;
            let parsed = if rar5 {
                parse_rar5(&bytes).map_err(wrong)?
            } else {
                parse_rar4(&bytes).map_err(wrong)?
            };
            match parsed {
                Parsed::Block {
                    block,
                    header,
                    data,
                } => break (block, header, data, prefix),
                Parsed::Need(more) if more > want && bytes.len() >= want => want = more,
                Parsed::Need(_) => return Err(wrong(bad("truncated header"))),
            }
        };
        let header = if sealed {
            prefix + header.next_multiple_of(16)
        } else {
            header
        };
        let next = position
            .checked_add(header)
            .and_then(|start| start.checked_add(stored))
            .filter(|&next| next <= size)
            .ok_or_else(|| bad("data runs past the volume"))?;
        match block {
            Block::End => break,
            Block::Headers(crypt) => {
                sealing = match crypt {
                    Some(crypt) => Sealing::Rar5(keys.key(crypt.recipe, None, crypt.check).await?),
                    None => Sealing::Rar4,
                };
            }
            Block::Main(Some(number)) if index.is_some_and(|index| number != index as u64) => {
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
    Ok(Listing {
        rar5,
        sealed: !matches!(sealing, Sealing::Open),
        entries,
    })
}
