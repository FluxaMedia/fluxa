use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom};

use bytes::Bytes;
use nzbdav_rar::{RarError, RarHeader, RarVersion, detect_version, parse_all_headers};

use super::UsenetError;
use super::fetch::Fetcher;
use super::file::RemoteFile;

#[derive(Debug, Clone)]
pub struct Entry {
    pub name: String,
    pub data: u64,
    pub packed: u64,
    pub unpacked: u64,
    pub stored: bool,
    pub encrypted: bool,
}

impl Entry {
    pub fn partial(&self) -> bool {
        self.packed < self.unpacked
    }
}

pub struct Volume {
    pub rar5: bool,
    pub entries: Vec<Entry>,
}

fn bad(why: impl ToString) -> UsenetError {
    UsenetError::BadArchive(why.to_string())
}

struct Fetched {
    chunks: BTreeMap<u64, Bytes>,
    position: u64,
    wanted: Option<u64>,
}

impl Read for Fetched {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        let chunk = self
            .chunks
            .range(..=self.position)
            .next_back()
            .and_then(|(&at, chunk)| chunk.get((self.position - at) as usize..))
            .filter(|rest| !rest.is_empty());
        let Some(rest) = chunk else {
            self.wanted.get_or_insert(self.position);
            return Ok(0);
        };
        let len = rest.len().min(out.len());
        out[..len].copy_from_slice(&rest[..len]);
        self.position += len as u64;
        Ok(len)
    }
}

impl Seek for Fetched {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        let target = match to {
            SeekFrom::Start(at) => Some(at),
            SeekFrom::Current(by) => self.position.checked_add_signed(by),
            SeekFrom::End(_) => None,
        };
        self.position = target.ok_or(std::io::ErrorKind::InvalidInput)?;
        Ok(self.position)
    }
}

pub async fn read_volume(
    fetcher: &Fetcher,
    file: &RemoteFile,
    index: usize,
    enough: impl Fn(&Entry) -> bool,
) -> Result<Volume, UsenetError> {
    let size = file.size(fetcher).await?;
    let mut fetched = Fetched {
        chunks: BTreeMap::new(),
        position: 0,
        wanted: Some(0),
    };
    loop {
        if let Some(at) = fetched.wanted.take().filter(|&at| at < size) {
            let (_, _, article, skip) = file.locate(fetcher, at).await?;
            let start = at - skip;
            fetched.chunks.insert(start, article.data.clone());
        }
        fetched.position = 0;
        let parsed = parse_all_headers(&mut fetched, None);
        let unread = fetched.wanted.is_some_and(|at| at < size);
        let headers = match parsed {
            Ok(headers) => headers,
            Err(_) if unread => continue,
            Err(RarError::EncryptedHeaders) => {
                return Err(UsenetError::UnsupportedArchive("encrypted headers"));
            }
            Err(error) => return Err(bad(error)),
        };
        let mut entries = Vec::new();
        for header in headers {
            match header {
                RarHeader::Archive(archive) => {
                    if archive
                        .volume_number
                        .is_some_and(|number| number as usize != index)
                    {
                        return Err(bad("volumes are out of order"));
                    }
                }
                RarHeader::File(file) => {
                    let name = file.filename.split('\0').next().unwrap_or_default();
                    entries.push(Entry {
                        name: name.to_owned(),
                        data: file.data_start_position,
                        packed: file.data_size,
                        unpacked: file.uncompressed_size,
                        stored: file.compression_method == 0,
                        encrypted: file.is_encrypted,
                    });
                }
                _ => {}
            }
        }
        if unread && !entries.iter().any(&enough) {
            continue;
        }
        if entries
            .iter()
            .any(|e| e.data > size || e.packed > size - e.data)
        {
            return Err(bad("data runs past the volume"));
        }
        let signature = fetched.chunks.get(&0).map_or(&[][..], |c| &c[..]);
        let rar5 = detect_version(signature) == Some(RarVersion::Rar5);
        return Ok(Volume { rar5, entries });
    }
}
