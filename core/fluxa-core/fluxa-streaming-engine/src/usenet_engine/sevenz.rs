use std::io::Read;
use std::sync::Arc;

use lzma_rust2::{Lzma2Reader, LzmaReader};

use super::UsenetError;
use super::crypt::{Keyring, Recipe};
use super::data::Data;
use super::fetch::Fetcher;

const MAX_HEADER: u64 = 16 << 20;
const MAX_ITEMS: u64 = 10_000;
const MAX_CODERS: u64 = 4;
const MAX_DICTIONARY: u32 = 64 << 20;
const START: u64 = 32;
const COPY: &[u8] = &[0x00];
const LZMA: &[u8] = &[0x03, 0x01, 0x01];
const LZMA2: &[u8] = &[0x21];
const AES: &[u8] = &[0x06, 0xf1, 0x07, 0x01];

pub struct Member {
    pub name: String,
    pub size: u64,
    pub encrypted: bool,
    pub data: Option<Arc<Data>>,
}

struct Coder {
    id: Vec<u8>,
    properties: Vec<u8>,
    unpacked: u64,
}

struct Folder {
    coders: Vec<Coder>,
    binds: Vec<(u64, u64)>,
    offset: u64,
    packed: u64,
    crc: Option<u32>,
    files: Vec<u64>,
}

impl Folder {
    fn chain(&self) -> Result<Vec<&Coder>, UsenetError> {
        let first = (0..self.coders.len() as u64)
            .find(|input| self.binds.iter().all(|(bound, _)| bound != input))
            .ok_or_else(|| bad("folder has no input"))?;
        let mut chain = Vec::new();
        let mut at = first;
        while chain.len() < self.coders.len() {
            chain.push(
                self.coders
                    .get(at as usize)
                    .ok_or_else(|| bad("invalid coder binding"))?,
            );
            match self.binds.iter().find(|(_, output)| *output == at) {
                Some((input, _)) => at = *input,
                None => break,
            }
        }
        if chain.len() != self.coders.len() {
            return Err(bad("invalid coder binding"));
        }
        Ok(chain)
    }

    fn unpacked(&self) -> Result<u64, UsenetError> {
        self.chain()?
            .last()
            .map(|coder| coder.unpacked)
            .ok_or_else(|| bad("empty folder"))
    }
}

fn bad(why: &str) -> UsenetError {
    UsenetError::BadArchive(why.to_owned())
}

struct Cursor<'a> {
    bytes: &'a [u8],
}

impl<'a> Cursor<'a> {
    fn take(&mut self, len: u64) -> Result<&'a [u8], UsenetError> {
        let (head, tail) = usize::try_from(len)
            .ok()
            .and_then(|len| self.bytes.split_at_checked(len))
            .ok_or_else(|| bad("truncated header"))?;
        self.bytes = tail;
        Ok(head)
    }

    fn u8(&mut self) -> Result<u8, UsenetError> {
        Ok(self.take(1)?[0])
    }

    fn u32(&mut self) -> Result<u32, UsenetError> {
        let mut out = [0; 4];
        out.copy_from_slice(self.take(4)?);
        Ok(u32::from_le_bytes(out))
    }

    fn number(&mut self) -> Result<u64, UsenetError> {
        let first = self.u8()?;
        let mut mask = 0x80;
        let mut value = 0;
        for i in 0..8 {
            if first & mask == 0 {
                return Ok(value | u64::from(first & (mask - 1)) << (8 * i));
            }
            value |= u64::from(self.u8()?) << (8 * i);
            mask >>= 1;
        }
        Ok(value)
    }

    fn count(&mut self) -> Result<u64, UsenetError> {
        Some(self.number()?)
            .filter(|&count| count <= MAX_ITEMS)
            .ok_or_else(|| bad("too many items"))
    }

    fn bits(&mut self, count: u64) -> Result<Vec<bool>, UsenetError> {
        let bytes = self.take(count.div_ceil(8))?;
        Ok((0..count as usize)
            .map(|i| bytes[i / 8] & (0x80 >> (i % 8)) != 0)
            .collect())
    }

    fn digests(&mut self, count: u64) -> Result<Vec<Option<u32>>, UsenetError> {
        let defined = match self.u8()? {
            0 => self.bits(count)?,
            _ => vec![true; count as usize],
        };
        defined
            .into_iter()
            .map(|defined| defined.then(|| self.u32()).transpose())
            .collect()
    }

    fn expect(&mut self, id: u8) -> Result<(), UsenetError> {
        match self.u8()? == id {
            true => Ok(()),
            false => Err(bad("unexpected header field")),
        }
    }

    fn folder(&mut self) -> Result<Folder, UsenetError> {
        let coders = self.count()?;
        if coders == 0 || coders > MAX_CODERS {
            return Err(UsenetError::UnsupportedArchive("unknown compression"));
        }
        let coders = (0..coders)
            .map(|_| {
                let flags = self.u8()?;
                let id = self.take(u64::from(flags & 0x0f))?.to_vec();
                if flags & 0x10 != 0 && (self.number()? != 1 || self.number()? != 1) {
                    return Err(UsenetError::UnsupportedArchive("branching compression"));
                }
                let properties = match flags & 0x20 != 0 {
                    true => {
                        let len = self.number()?;
                        self.take(len)?.to_vec()
                    }
                    false => Vec::new(),
                };
                Ok(Coder {
                    id,
                    properties,
                    unpacked: 0,
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let binds = (1..coders.len())
            .map(|_| Ok((self.number()?, self.number()?)))
            .collect::<Result<Vec<_>, UsenetError>>()?;
        Ok(Folder {
            coders,
            binds,
            offset: 0,
            packed: 0,
            crc: None,
            files: Vec::new(),
        })
    }

    fn streams(&mut self) -> Result<Vec<Folder>, UsenetError> {
        let mut position = 0;
        let mut sizes = Vec::new();
        let mut folders = Vec::new();
        let mut id = self.u8()?;
        if id == 0x06 {
            position = self.number()?;
            let count = self.count()?;
            loop {
                match self.u8()? {
                    0x00 => break,
                    0x09 => {
                        sizes = (0..count)
                            .map(|_| self.number())
                            .collect::<Result<_, _>>()?;
                    }
                    0x0a => {
                        self.digests(count)?;
                    }
                    _ => return Err(bad("unexpected pack field")),
                }
            }
            id = self.u8()?;
        }
        if id == 0x07 {
            self.expect(0x0b)?;
            let count = self.count()?;
            self.expect(0)?;
            folders = (0..count)
                .map(|_| self.folder())
                .collect::<Result<_, _>>()?;
            self.expect(0x0c)?;
            for folder in &mut folders {
                for coder in &mut folder.coders {
                    coder.unpacked = self.number()?;
                }
            }
            loop {
                match self.u8()? {
                    0x00 => break,
                    0x0a => {
                        let digests = self.digests(count)?;
                        for (folder, crc) in folders.iter_mut().zip(digests) {
                            folder.crc = crc;
                        }
                    }
                    _ => return Err(bad("unexpected unpack field")),
                }
            }
            id = self.u8()?;
        }
        if folders.len() != sizes.len() {
            return Err(UsenetError::UnsupportedArchive("branching compression"));
        }
        let mut offset = position;
        for (folder, packed) in folders.iter_mut().zip(sizes) {
            folder.offset = offset;
            folder.packed = packed;
            offset = offset
                .checked_add(packed)
                .ok_or_else(|| bad("pack streams overflow"))?;
        }
        let mut counts = vec![1; folders.len()];
        let mut listed = false;
        if id == 0x08 {
            loop {
                match self.u8()? {
                    0x00 => break,
                    0x0d => {
                        for count in &mut counts {
                            *count = self.count()?;
                        }
                    }
                    0x09 => {
                        listed = true;
                        for (folder, &count) in folders.iter_mut().zip(&counts) {
                            let mut left = folder.unpacked()?;
                            for _ in 1..count {
                                let size = self.number()?;
                                left = left
                                    .checked_sub(size)
                                    .ok_or_else(|| bad("files exceed their folder"))?;
                                folder.files.push(size);
                            }
                            if count > 0 {
                                folder.files.push(left);
                            }
                        }
                    }
                    0x0a => {
                        let unknown = folders
                            .iter()
                            .zip(&counts)
                            .filter(|(folder, count)| **count != 1 || folder.crc.is_none())
                            .map(|(_, count)| count)
                            .sum::<u64>();
                        self.digests(unknown.min(MAX_ITEMS))?;
                    }
                    _ => return Err(bad("unexpected substream field")),
                }
            }
            id = self.u8()?;
        }
        if !listed {
            for (folder, &count) in folders.iter_mut().zip(&counts) {
                if count == 1 {
                    folder.files = vec![folder.unpacked()?];
                }
            }
        }
        if id != 0x00 {
            return Err(bad("unterminated stream table"));
        }
        Ok(folders)
    }
}

async fn aes_layer(
    keys: &Keyring,
    coder: &Coder,
    sealed: Arc<Data>,
) -> Result<Arc<Data>, UsenetError> {
    let mut x = Cursor {
        bytes: &coder.properties,
    };
    let first = x.u8()?;
    let (mut salt_len, mut iv_len) = (0, 0);
    if first & 0xc0 != 0 {
        let second = x.u8()?;
        salt_len = u64::from((first >> 7) + (second >> 4));
        iv_len = u64::from((first >> 6 & 1) + (second & 0x0f));
    }
    let salt = x.take(salt_len)?.to_vec();
    let mut iv = [0; 16];
    iv[..iv_len as usize].copy_from_slice(x.take(iv_len)?);
    let recipe = Recipe::Seven {
        salt,
        power: first & 0x3f,
    };
    let key = keys.key(recipe, Some(iv), None).await?;
    Ok(Arc::new(Data::Cbc {
        of: sealed,
        key,
        len: coder.unpacked,
    }))
}

fn inflate(coder: &Coder, input: &[u8]) -> Result<Vec<u8>, UsenetError> {
    let size = coder.unpacked;
    if size > MAX_HEADER {
        return Err(bad("oversized header"));
    }
    let broken = |_| bad("the header does not decompress");
    let dictionary = |raw: u32| raw.clamp(4096, MAX_DICTIONARY);
    let mut out = vec![0; size as usize];
    if coder.id == LZMA {
        let [props, a, b, c, d] = coder.properties[..] else {
            return Err(bad("invalid LZMA properties"));
        };
        let dict = dictionary(u32::from_le_bytes([a, b, c, d]));
        LzmaReader::new_with_props(input, size, props, dict, None)
            .map_err(broken)?
            .read_exact(&mut out)
            .map_err(broken)?;
    } else {
        let &[bits] = &coder.properties[..] else {
            return Err(bad("invalid LZMA2 properties"));
        };
        let raw = match bits {
            0..40 => (2 | u32::from(bits & 1)) << (bits / 2 + 11),
            _ => MAX_DICTIONARY,
        };
        Lzma2Reader::new(input, dictionary(raw), None)
            .read_exact(&mut out)
            .map_err(broken)?;
    }
    Ok(out)
}

async fn encoded_header(
    fetcher: &Fetcher,
    keys: &Keyring,
    archive: &Arc<Data>,
    folder: &Folder,
) -> Result<Vec<u8>, UsenetError> {
    if folder.packed > MAX_HEADER {
        return Err(bad("oversized header"));
    }
    let start = START
        .checked_add(folder.offset)
        .ok_or_else(|| bad("invalid header offset"))?;
    let mut data = Data::slice(archive.clone(), start, folder.packed);
    let mut encrypted = false;
    let mut plain = None;
    for coder in folder.chain()? {
        if coder.id == AES && plain.is_none() {
            data = aes_layer(keys, coder, data).await?;
            encrypted = true;
        } else if coder.id == LZMA || coder.id == LZMA2 || coder.id == COPY {
            let input = match plain.take() {
                Some(input) => input,
                None => {
                    let len = data.len(fetcher).await?.min(MAX_HEADER);
                    data.read(fetcher, 0, len as usize).await?
                }
            };
            plain = Some(match coder.id == COPY {
                true => input,
                false => inflate(coder, &input).map_err(|error| match encrypted {
                    true => UsenetError::Password,
                    false => error,
                })?,
            });
        } else {
            return Err(UsenetError::UnsupportedArchive(
                "unknown header compression",
            ));
        }
    }
    let out = match plain {
        Some(out) => out,
        None => {
            let len = folder.unpacked()?.min(MAX_HEADER);
            data.read(fetcher, 0, len as usize).await?
        }
    };
    if folder.crc.is_some_and(|crc| crc32fast::hash(&out) != crc) {
        return Err(match encrypted {
            true => UsenetError::Password,
            false => bad("header CRC mismatch"),
        });
    }
    Ok(out)
}

fn names(bytes: &[u8]) -> Vec<String> {
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&pair| u16::from_le_bytes(pair))
        .collect();
    units
        .split(|&unit| unit == 0)
        .map(String::from_utf16_lossy)
        .collect()
}

fn files(x: &mut Cursor) -> Result<(Vec<String>, Vec<bool>), UsenetError> {
    let count = x.count()?;
    let mut empty = vec![false; count as usize];
    let mut titles = Vec::new();
    loop {
        let kind = x.u8()?;
        if kind == 0 {
            break;
        }
        let len = x.number()?;
        let mut field = Cursor {
            bytes: x.take(len)?,
        };
        match kind {
            0x0e => empty = field.bits(count)?,
            0x11 => {
                field.expect(0)?;
                titles = names(field.bytes);
            }
            _ => {}
        }
    }
    titles.resize(count as usize, String::new());
    Ok((titles, empty))
}

pub async fn members(
    fetcher: &Fetcher,
    keys: &Keyring,
    archive: &Arc<Data>,
) -> Result<Vec<Member>, UsenetError> {
    let size = archive.len(fetcher).await?;
    if size < START {
        return Err(bad("not a 7z archive"));
    }
    let start = archive.read(fetcher, 0, START as usize).await?;
    if !start.starts_with(b"7z\xbc\xaf\x27\x1c") {
        return Err(bad("not a 7z archive"));
    }
    let mut x = Cursor {
        bytes: &start[12..],
    };
    let mut offset = [0; 8];
    offset.copy_from_slice(x.take(8)?);
    let mut len = [0; 8];
    len.copy_from_slice(x.take(8)?);
    let crc = x.u32()?;
    let (offset, len) = (u64::from_le_bytes(offset), u64::from_le_bytes(len));
    let at = START
        .checked_add(offset)
        .filter(|at| len <= MAX_HEADER && at.checked_add(len).is_some_and(|end| end <= size))
        .ok_or_else(|| bad("the header is outside the archive"))?;
    let mut header = archive.read(fetcher, at, len as usize).await?;
    if crc32fast::hash(&header) != crc {
        return Err(bad("header CRC mismatch"));
    }
    let mut headers_sealed = false;
    if header.first() == Some(&0x17) {
        let folders = Cursor {
            bytes: &header[1..],
        }
        .streams()?;
        let folder = folders.first().ok_or_else(|| bad("empty header"))?;
        headers_sealed = folder.coders.iter().any(|coder| coder.id == AES);
        header = encoded_header(fetcher, keys, archive, folder).await?;
    }
    let mut x = Cursor { bytes: &header };
    x.expect(0x01)?;
    let mut folders = Vec::new();
    let mut listing = None;
    loop {
        match x.u8()? {
            0x00 => break,
            0x04 => folders = x.streams()?,
            0x05 => listing = Some(files(&mut x)?),
            _ => return Err(UsenetError::UnsupportedArchive("unknown 7z header")),
        }
    }
    let (titles, empty) = listing.ok_or_else(|| bad("the archive lists no files"))?;
    let mut streams = Vec::new();
    for folder in &folders {
        let chain = folder.chain()?;
        let encrypted = headers_sealed || chain.iter().any(|coder| coder.id == AES);
        let stored = chain
            .iter()
            .all(|coder| coder.id == COPY || coder.id == AES);
        let mut data = None;
        if stored {
            let start = START
                .checked_add(folder.offset)
                .filter(|at| at.checked_add(folder.packed).is_some_and(|end| end <= size))
                .ok_or_else(|| bad("data runs past the archive"))?;
            let mut layer = Data::slice(archive.clone(), start, folder.packed);
            for coder in chain.iter().filter(|coder| coder.id == AES) {
                layer = aes_layer(keys, coder, layer).await?;
            }
            data = Some(layer);
        }
        let mut within = 0u64;
        for &len in &folder.files {
            let member = data.clone().map(|data| Data::slice(data, within, len));
            streams.push((len, encrypted, member));
            within = within
                .checked_add(len)
                .ok_or_else(|| bad("files exceed their folder"))?;
        }
    }
    let mut streams = streams.into_iter();
    Ok(titles
        .into_iter()
        .zip(empty)
        .filter(|(_, empty)| !empty)
        .filter_map(|(name, _)| {
            let (size, encrypted, data) = streams.next()?;
            Some(Member {
                name,
                size,
                encrypted,
                data,
            })
        })
        .collect())
}
