use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use bytes::Bytes;

use super::UsenetError;
use super::fetch::{Fetcher, Pending};
use super::file::RemoteFile;
use super::nzb::NzbFile;
use super::rar::{Entry, read_volume};

struct Extent {
    file: Arc<RemoteFile>,
    volume: usize,
    offset: u64,
    len: u64,
    start: u64,
    verified: AtomicBool,
}

impl Extent {
    fn new(file: Arc<RemoteFile>, volume: usize, offset: u64, len: u64, verified: bool) -> Self {
        Self {
            file,
            volume,
            offset,
            len,
            start: 0,
            verified: AtomicBool::new(verified),
        }
    }
}

pub struct Content {
    pub name: String,
    pub size: u64,
    extents: Vec<Extent>,
}

fn bad(why: &str) -> UsenetError {
    UsenetError::BadArchive(why.to_owned())
}

fn is_video(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let extension = name.rsplit_once('.').map_or("", |(_, e)| e);
    let video = [
        "mkv", "mp4", "avi", "m4v", "mov", "ts", "m2ts", "webm", "wmv", "mpg", "mpeg",
    ];
    video.contains(&extension)
        && !name
            .split(['.', ' ', '-', '_', '/', '\\'])
            .any(|w| w == "sample")
}

fn volume_of(name: &str) -> Option<(String, usize)> {
    let lower = name.to_ascii_lowercase();
    let (stem, extension) = lower.rsplit_once('.')?;
    if extension == "rar" {
        if let Some((set, part)) = stem.rsplit_once(".part")
            && let Ok(part) = part.parse::<usize>()
        {
            return Some((set.to_owned(), part.checked_sub(1)?));
        }
        return Some((stem.to_owned(), 0));
    }
    let mut chars = extension.chars();
    let letter = chars.next().filter(|c| ('r'..='z').contains(c))?;
    let digits = chars.as_str();
    if digits.len() < 2 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let number: usize = digits.parse().ok()?;
    let index = number.checked_add((letter as usize - 'r' as usize) * 100 + 1)?;
    Some((stem.to_owned(), index))
}

fn vint_len(mut value: usize) -> u64 {
    let mut len = 1;
    while value >= 0x80 {
        value >>= 7;
        len += 1;
    }
    len
}

struct Archive<'a> {
    fetcher: &'a Fetcher,
    volumes: Vec<Arc<RemoteFile>>,
}

impl Archive<'_> {
    async fn continuation(&self, volume: usize, name: &str) -> Result<(bool, Entry), UsenetError> {
        let file = self
            .volumes
            .get(volume)
            .ok_or_else(|| bad("missing volume"))?;
        let header = read_volume(self.fetcher, file, volume, |_| true).await?;
        let entry = header
            .entries
            .into_iter()
            .next()
            .filter(|e| e.before && e.name == name && e.stored && !e.encrypted)
            .ok_or_else(|| bad("continuation does not match the video"))?;
        Ok((header.rar5, entry))
    }

    fn extent(&self, volume: usize, entry: &Entry) -> Extent {
        let file = self.volumes[volume].clone();
        Extent::new(file, volume, entry.data, entry.packed, true)
    }

    async fn predict(&self, first: &Entry, start: usize) -> Option<Vec<Extent>> {
        let second = start + 1;
        let last = self.volumes.len() - 1;
        if last <= second {
            return None;
        }
        let (rar5, middle) = self.continuation(second, &first.name).await.ok()?;
        let (_, tail) = self.continuation(last, &first.name).await.ok()?;
        if !middle.after || tail.after {
            return None;
        }
        let mut extents = vec![self.extent(start, first), self.extent(second, &middle)];
        let mut total = first
            .packed
            .checked_add(middle.packed)?
            .checked_add(tail.packed)?;
        for volume in second + 1..last {
            let shift = if rar5 {
                vint_len(volume) - vint_len(second)
            } else {
                0
            };
            let len = middle.packed.checked_sub(shift)?;
            total = total.checked_add(len)?;
            let file = self.volumes[volume].clone();
            extents.push(Extent::new(file, volume, middle.data + shift, len, false));
        }
        extents.push(self.extent(last, &tail));
        (total == first.unpacked).then_some(extents)
    }

    async fn map(self) -> Result<(String, u64, Vec<Extent>), UsenetError> {
        let mut found = None;
        for (volume, file) in self.volumes.iter().enumerate().take(3) {
            let header = read_volume(self.fetcher, file, volume, |_| false).await?;
            let video = header
                .entries
                .into_iter()
                .filter(|e| !e.directory && !e.before && is_video(&e.name))
                .max_by_key(|e| e.unpacked);
            if let Some(entry) = video {
                found = Some((volume, entry));
                break;
            }
        }
        let (start, first) = found.ok_or(UsenetError::NoVideo)?;
        if first.encrypted {
            return Err(UsenetError::UnsupportedArchive("encrypted video"));
        }
        if !first.stored {
            return Err(UsenetError::UnsupportedArchive("compressed video"));
        }
        let mut extents = vec![self.extent(start, &first)];
        if first.after {
            if let Some(predicted) = self.predict(&first, start).await {
                extents = predicted;
            } else {
                for volume in start + 1.. {
                    let (_, entry) = self.continuation(volume, &first.name).await?;
                    extents.push(self.extent(volume, &entry));
                    if !entry.after {
                        break;
                    }
                }
            }
        }
        let name = first.name.rsplit(['/', '\\']).next().unwrap_or_default();
        Ok((name.to_owned(), first.unpacked, extents))
    }
}

impl Content {
    pub async fn open(fetcher: &Fetcher, files: Vec<NzbFile>) -> Result<Self, UsenetError> {
        let mut videos = Vec::new();
        let mut sets: HashMap<String, Vec<(usize, NzbFile)>> = HashMap::new();
        for file in files {
            if let Some((set, volume)) = volume_of(&file.name) {
                sets.entry(set).or_default().push((volume, file));
            } else if is_video(&file.name) {
                videos.push(file);
            }
        }
        let video = videos.into_iter().max_by_key(NzbFile::wire_size);
        let set = sets
            .into_values()
            .max_by_key(|set| set.iter().map(|(_, f)| f.wire_size()).sum::<u64>());
        let video_size = video.as_ref().map_or(0, NzbFile::wire_size);
        let set_size = set
            .as_ref()
            .map_or(0, |s| s.iter().map(|(_, f)| f.wire_size()).sum());
        if video_size > set_size
            && let Some(video) = video
        {
            let name = video.name.clone();
            let file = Arc::new(RemoteFile::new(video));
            let size = file.size(fetcher).await?;
            return Ok(Self {
                name,
                size,
                extents: vec![Extent::new(file, 0, 0, size, true)],
            });
        }
        let mut set = set.ok_or(UsenetError::NoVideo)?;
        set.sort_by_key(|(volume, _)| *volume);
        if set.iter().enumerate().any(|(i, (volume, _))| i != *volume) {
            return Err(bad("the NZB is missing volumes"));
        }
        let archive = Archive {
            fetcher,
            volumes: set
                .into_iter()
                .map(|(_, f)| Arc::new(RemoteFile::new(f)))
                .collect(),
        };
        let (name, size, mut extents) = archive.map().await?;
        let mut start = 0u64;
        for extent in &mut extents {
            extent.start = start;
            start = start
                .checked_add(extent.len)
                .ok_or_else(|| bad("stored data is larger than any file"))?;
        }
        if start != size || size == 0 {
            return Err(bad("stored data does not add up to the video size"));
        }
        Ok(Self {
            name,
            size,
            extents,
        })
    }

    async fn verify(&self, fetcher: &Fetcher, extent: &Extent) -> Result<(), UsenetError> {
        if extent.verified.load(Ordering::Relaxed) {
            return Ok(());
        }
        let header = read_volume(fetcher, &extent.file, extent.volume, |_| true).await?;
        let matches = header
            .entries
            .first()
            .is_some_and(|e| e.data == extent.offset && e.packed == extent.len);
        if !matches {
            return Err(bad("a volume does not match the predicted layout"));
        }
        extent.verified.store(true, Ordering::Relaxed);
        Ok(())
    }
}

pub struct Reader {
    content: Arc<Content>,
    fetcher: Arc<Fetcher>,
    position: u64,
    window: HashMap<Arc<str>, Pending>,
}

impl Reader {
    pub fn new(content: Arc<Content>, fetcher: Arc<Fetcher>, position: u64) -> Self {
        Self {
            content,
            fetcher,
            position,
            window: HashMap::new(),
        }
    }

    pub async fn chunk(&mut self, limit: u64) -> Result<Bytes, UsenetError> {
        let content = self.content.clone();
        let at = content
            .extents
            .partition_point(|e| e.start + e.len <= self.position);
        let extent = content
            .extents
            .get(at)
            .ok_or_else(|| bad("read past the end"))?;
        content.verify(&self.fetcher, extent).await?;
        let into = self.position - extent.start;
        let (index, _, article, skip) = extent
            .file
            .locate(&self.fetcher, extent.offset + into)
            .await?;
        self.read_ahead(at, index, article.data.len());
        let available = (article.data.len() as u64 - skip)
            .min(extent.len - into)
            .min(limit);
        self.position += available;
        Ok(article
            .data
            .slice(skip as usize..(skip + available) as usize))
    }

    fn read_ahead(&mut self, at: usize, index: usize, article_len: usize) {
        let settings = self.fetcher.settings;
        let affordable = settings.cache_bytes / 2 / article_len.max(1);
        let count = settings.read_ahead.min(affordable);
        let upcoming = self.content.extents[at..]
            .iter()
            .enumerate()
            .flat_map(|(i, extent)| {
                let from = if i == 0 { index + 1 } else { 0 };
                extent.file.ids.iter().skip(from)
            })
            .take(count);
        let mut window = HashMap::with_capacity(count);
        for id in upcoming {
            let pending = self
                .window
                .remove(id)
                .unwrap_or_else(|| self.fetcher.request(id, false));
            window.insert(id.clone(), pending);
        }
        self.window = window;
    }
}
