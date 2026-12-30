use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use bytes::Bytes;
use futures_util::future::BoxFuture;

use super::UsenetError;
use super::crypt::Key;
use super::fetch::Fetcher;
use super::file::RemoteFile;
use super::rar;

const DECRYPT_STEP: u64 = 64 << 10;

pub enum Data {
    File(Arc<RemoteFile>),
    Slice {
        of: Arc<Data>,
        offset: u64,
        len: u64,
    },
    Join {
        parts: Vec<Part>,
        len: u64,
    },
    Cbc {
        of: Arc<Data>,
        key: Key,
        len: u64,
    },
}

pub struct Part {
    start: u64,
    len: u64,
    data: Arc<Data>,
    check: Option<(rar::Volume, AtomicBool)>,
}

fn bad(why: &str) -> UsenetError {
    UsenetError::BadArchive(why.to_owned())
}

impl Data {
    pub fn file(file: Arc<RemoteFile>) -> Arc<Self> {
        Arc::new(Self::File(file))
    }

    pub fn slice(of: Arc<Data>, offset: u64, len: u64) -> Arc<Self> {
        Arc::new(Self::Slice { of, offset, len })
    }

    pub fn join(
        parts: impl IntoIterator<Item = (Arc<Data>, u64, Option<rar::Volume>)>,
    ) -> Result<Arc<Self>, UsenetError> {
        let mut len = 0u64;
        let mut joined = Vec::new();
        for (data, part_len, check) in parts {
            joined.push(Part {
                start: len,
                len: part_len,
                data,
                check: check.map(|check| (check, AtomicBool::new(false))),
            });
            len = len
                .checked_add(part_len)
                .ok_or_else(|| bad("stored data is larger than any file"))?;
        }
        Ok(Arc::new(Self::Join { parts: joined, len }))
    }

    pub async fn len(&self, fetcher: &Fetcher) -> Result<u64, UsenetError> {
        match self {
            Self::File(file) => file.size(fetcher).await,
            Self::Slice { len, .. } | Self::Join { len, .. } | Self::Cbc { len, .. } => Ok(*len),
        }
    }

    pub fn chunk<'a>(
        &'a self,
        fetcher: &'a Fetcher,
        offset: u64,
        limit: u64,
    ) -> BoxFuture<'a, Result<Bytes, UsenetError>> {
        Box::pin(async move {
            match self {
                Self::File(file) => {
                    let (_, _, article, skip) = file.locate(fetcher, offset).await?;
                    let skip = skip as usize;
                    let take = (article.data.len() - skip).min(limit as usize);
                    Ok(article.data.slice(skip..skip + take))
                }
                Self::Slice {
                    of,
                    offset: base,
                    len,
                } => {
                    let left = len
                        .checked_sub(offset)
                        .filter(|left| *left > 0)
                        .ok_or_else(|| bad("read past the end"))?;
                    of.chunk(fetcher, base + offset, limit.min(left)).await
                }
                Self::Join { parts, .. } => {
                    let part = parts
                        .get(parts.partition_point(|part| part.start + part.len <= offset))
                        .ok_or_else(|| bad("read past the end"))?;
                    if let Some((volume, verified)) = &part.check
                        && !verified.load(Ordering::Relaxed)
                    {
                        volume.verify(fetcher).await?;
                        verified.store(true, Ordering::Relaxed);
                    }
                    let into = offset - part.start;
                    part.data
                        .chunk(fetcher, into, limit.min(part.len - into))
                        .await
                }
                Self::Cbc { of, key, len } => {
                    let left = len
                        .checked_sub(offset)
                        .filter(|left| *left > 0)
                        .ok_or_else(|| bad("read past the end"))?;
                    let take = limit.min(left).min(DECRYPT_STEP);
                    let first = offset / 16 * 16;
                    let end = (offset + take).next_multiple_of(16);
                    let from = first.saturating_sub(16);
                    let mut sealed = of.read(fetcher, from, (end - from) as usize).await?;
                    let mut iv = key.iv;
                    if first > 0 {
                        iv.copy_from_slice(&sealed[..16]);
                        sealed.drain(..16);
                    }
                    key.cipher.cbc(iv, &mut sealed);
                    let skip = (offset - first) as usize;
                    Ok(Bytes::from(sealed).slice(skip..skip + take as usize))
                }
            }
        })
    }

    pub async fn read(
        &self,
        fetcher: &Fetcher,
        offset: u64,
        len: usize,
    ) -> Result<Vec<u8>, UsenetError> {
        let mut out = Vec::with_capacity(len);
        while out.len() < len {
            let chunk = self
                .chunk(fetcher, offset + out.len() as u64, (len - out.len()) as u64)
                .await?;
            if chunk.is_empty() {
                return Err(bad("read past the end"));
            }
            out.extend_from_slice(&chunk);
        }
        Ok(out)
    }

    pub fn upcoming(&self, offset: Option<u64>, count: usize, ids: &mut Vec<Arc<str>>) {
        match self {
            Self::File(file) => file.upcoming(offset, count, ids),
            Self::Slice {
                of, offset: base, ..
            } => of.upcoming(offset.map(|offset| base + offset), count, ids),
            Self::Join { parts, .. } => {
                let at = offset.map_or(0, |offset| {
                    parts.partition_point(|part| part.start + part.len <= offset)
                });
                for (i, part) in parts.iter().enumerate().skip(at) {
                    if ids.len() >= count {
                        break;
                    }
                    let into = offset.filter(|_| i == at).map(|offset| offset - part.start);
                    part.data.upcoming(into, count, ids);
                }
            }
            Self::Cbc { of, .. } => of.upcoming(offset, count, ids),
        }
    }
}
