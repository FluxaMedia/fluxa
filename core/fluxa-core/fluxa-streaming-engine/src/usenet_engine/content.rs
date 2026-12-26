use std::collections::HashMap;
use std::sync::Arc;

use bytes::Bytes;
use futures_util::future::{BoxFuture, try_join_all};

use super::UsenetError;
use super::crypt::Keyring;
use super::data::Data;
use super::fetch::{Fetcher, Pending};
use super::file::RemoteFile;
use super::nzb::NzbFile;
use super::rar::{self, Crypt, Entry, read_volume};
use super::sevenz;

const DEPTH: u8 = 2;

pub struct Content {
    pub name: String,
    pub size: u64,
    data: Arc<Data>,
}

struct Member {
    name: String,
    size: u64,
    wire: u64,
    data: Arc<Data>,
}

enum Archive {
    Video(Member),
    Split(Vec<Member>),
    Rar(Vec<Member>),
    Seven(Vec<Member>),
}

fn bad(why: &str) -> UsenetError {
    UsenetError::BadArchive(why.to_owned())
}

fn base_name(name: &str) -> &str {
    name.rsplit(['/', '\\']).next().unwrap_or(name)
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

fn looks_like(name: &str, head: &[u8]) -> bool {
    let at = |offset: usize, magic: &[u8]| head.get(offset..offset + magic.len()) == Some(magic);
    let name = name.to_ascii_lowercase();
    match name.rsplit_once('.').map_or("", |(_, e)| e) {
        "mkv" | "webm" => at(0, b"\x1a\x45\xdf\xa3"),
        "mp4" | "m4v" | "mov" => at(4, b"ftyp") || at(4, b"moov") || at(4, b"mdat"),
        "avi" => at(0, b"RIFF"),
        "ts" => at(0, b"\x47"),
        _ => true,
    }
}

fn rar_volume(name: &str) -> Option<(String, usize)> {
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

fn split_part(name: &str) -> Option<(String, usize)> {
    let lower = name.to_ascii_lowercase();
    let (stem, digits) = lower.rsplit_once('.')?;
    if digits.len() != 3 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let part = digits.parse::<usize>().ok()?.checked_sub(1)?;
    (stem.ends_with(".7z") || is_video(stem)).then(|| (stem.to_owned(), part))
}

fn best_set(members: Vec<Member>) -> Result<Archive, UsenetError> {
    let mut sets: HashMap<(u8, String), Vec<(usize, Member)>> = HashMap::new();
    for member in members {
        let name = base_name(&member.name).to_owned();
        let key = if let Some((set, index)) = rar_volume(&name) {
            ((0, set), index)
        } else if let Some((set, index)) = split_part(&name) {
            ((if set.ends_with(".7z") { 1 } else { 2 }, set), index)
        } else if name.to_ascii_lowercase().ends_with(".7z") {
            ((1, name.to_ascii_lowercase()), 0)
        } else if is_video(&name) {
            ((3, name), 0)
        } else {
            continue;
        };
        sets.entry(key.0).or_default().push((key.1, member));
    }
    let ((kind, _), mut set) = sets
        .into_iter()
        .max_by_key(|(_, set)| set.iter().map(|(_, m)| m.wire).sum::<u64>())
        .ok_or(UsenetError::NoVideo)?;
    set.sort_by_key(|(index, _)| *index);
    if set.iter().enumerate().any(|(i, (index, _))| i != *index) {
        return Err(bad("the NZB is missing volumes"));
    }
    let mut set = set.into_iter().map(|(_, member)| member);
    Ok(match kind {
        0 => Archive::Rar(set.collect()),
        1 => Archive::Seven(set.collect()),
        2 => Archive::Split(set.collect()),
        _ => Archive::Video(set.next().ok_or(UsenetError::NoVideo)?),
    })
}

fn vint_len(mut value: usize) -> u64 {
    let mut len = 1;
    while value >= 0x80 {
        value >>= 7;
        len += 1;
    }
    len
}

struct Stored {
    volume: usize,
    offset: u64,
    len: u64,
    checked: bool,
}

struct Found {
    name: String,
    unpacked: u64,
    crypt: Option<Crypt>,
    parts: Vec<Stored>,
}

impl Found {
    fn new(volume: usize, entry: Entry) -> Self {
        Self {
            parts: vec![Stored::of(volume, &entry)],
            name: entry.name,
            unpacked: entry.unpacked,
            crypt: entry.crypt,
        }
    }

    fn packed(&self) -> u64 {
        match self.crypt {
            Some(_) => self.unpacked.saturating_add(15) / 16 * 16,
            None => self.unpacked,
        }
    }
}

impl Stored {
    fn of(volume: usize, entry: &Entry) -> Self {
        Self {
            volume,
            offset: entry.data,
            len: entry.packed,
            checked: true,
        }
    }
}

struct Rar<'a> {
    fetcher: &'a Fetcher,
    keys: &'a Arc<Keyring>,
    volumes: Vec<Member>,
}

impl Rar<'_> {
    async fn continuation(
        &self,
        volume: usize,
        name: &str,
    ) -> Result<(rar::Listing, Entry), UsenetError> {
        let data = &self
            .volumes
            .get(volume)
            .ok_or_else(|| bad("missing volume"))?
            .data;
        let mut header = read_volume(self.fetcher, self.keys, data, Some(volume), |_| true).await?;
        let entry = std::mem::take(&mut header.entries)
            .into_iter()
            .next()
            .filter(|e| e.before && e.name == name && e.stored)
            .ok_or_else(|| bad("continuation does not match the video"))?;
        Ok((header, entry))
    }

    async fn predict(&self, found: &Found, start: usize) -> Option<Vec<Stored>> {
        let second = start + 1;
        let last = self.volumes.len() - 1;
        if last <= second {
            return None;
        }
        let (listing, middle) = self.continuation(second, &found.name).await.ok()?;
        let (_, tail) = self.continuation(last, &found.name).await.ok()?;
        if !middle.after || tail.after {
            return None;
        }
        let first = &found.parts[0];
        let shifts: &[bool] = match (listing.rar5, listing.sealed) {
            (true, false) => &[true],
            (true, true) => &[false, true],
            (false, _) => &[false],
        };
        shifts.iter().find_map(|&shifting| {
            let mut parts = vec![
                Stored {
                    volume: start,
                    ..*first
                },
                Stored::of(second, &middle),
            ];
            let mut total = first
                .len
                .checked_add(middle.packed)?
                .checked_add(tail.packed)?;
            for volume in second + 1..last {
                let shift = match shifting {
                    true => vint_len(volume) - vint_len(second),
                    false => 0,
                };
                let len = middle.packed.checked_sub(shift)?;
                total = total.checked_add(len)?;
                parts.push(Stored {
                    volume,
                    offset: middle.data + shift,
                    len,
                    checked: false,
                });
            }
            parts.push(Stored::of(last, &tail));
            (total == found.packed()).then_some(parts)
        })
    }

    async fn find(&self) -> Result<Option<Found>, UsenetError> {
        for (volume, member) in self.volumes.iter().enumerate().take(3) {
            let header = read_volume(self.fetcher, self.keys, &member.data, Some(volume), |e| {
                is_video(&e.name)
            })
            .await?;
            let video = header
                .entries
                .into_iter()
                .filter(|e| !e.directory && !e.before && is_video(&e.name))
                .max_by_key(|e| e.unpacked);
            let Some(entry) = video else {
                continue;
            };
            if !entry.stored {
                return Err(UsenetError::UnsupportedArchive("compressed video"));
            }
            let continues = entry.after;
            let mut found = Found::new(volume, entry);
            if continues {
                match self.predict(&found, volume).await {
                    Some(parts) => found.parts = parts,
                    None => {
                        for next in volume + 1.. {
                            let (_, entry) = self.continuation(next, &found.name).await?;
                            found.parts.push(Stored::of(next, &entry));
                            if !entry.after {
                                break;
                            }
                        }
                    }
                }
            }
            return Ok(Some(found));
        }
        Ok(None)
    }

    async fn list(&self) -> Result<Vec<Found>, UsenetError> {
        let mut files: Vec<Found> = Vec::new();
        for (volume, member) in self.volumes.iter().enumerate() {
            let header = read_volume(self.fetcher, self.keys, &member.data, Some(volume), |_| {
                false
            })
            .await?;
            for entry in header.entries {
                if entry.directory || !entry.stored {
                    continue;
                }
                match files.last_mut() {
                    Some(file) if entry.before && file.name == entry.name => {
                        file.parts.push(Stored::of(volume, &entry));
                    }
                    _ if entry.before => return Err(bad("a volume continues an unknown file")),
                    _ => files.push(Found::new(volume, entry)),
                }
            }
        }
        Ok(files)
    }

    async fn member(&self, found: Found) -> Result<(Member, bool), UsenetError> {
        let total = found
            .parts
            .iter()
            .try_fold(0u64, |total, part| total.checked_add(part.len));
        if total != Some(found.packed()) || found.unpacked == 0 {
            return Err(bad("stored data does not add up to the file size"));
        }
        let wire = found.unpacked;
        let mut data = Data::join(found.parts.iter().map(|part| {
            let volume = self.volumes[part.volume].data.clone();
            let check = (!part.checked).then(|| rar::Volume {
                data: volume.clone(),
                keys: self.keys.clone(),
                index: part.volume,
                offset: part.offset,
                len: part.len,
            });
            (Data::slice(volume, part.offset, part.len), part.len, check)
        }))?;
        let mut unproven = false;
        if let Some(crypt) = found.crypt {
            unproven = crypt.check.is_none();
            let key = self.keys.key(crypt.recipe, crypt.iv, crypt.check).await?;
            data = Arc::new(Data::Cbc {
                of: data,
                key,
                len: found.unpacked,
            });
        }
        let member = Member {
            name: found.name,
            size: found.unpacked,
            wire,
            data,
        };
        Ok((member, unproven))
    }
}

async fn prove(fetcher: &Fetcher, member: &Member) -> Result<(), UsenetError> {
    let head = member
        .data
        .read(fetcher, 0, member.size.min(16) as usize)
        .await?;
    match looks_like(&member.name, &head) {
        true => Ok(()),
        false => Err(UsenetError::Password),
    }
}

async fn join(fetcher: &Fetcher, parts: Vec<Member>) -> Result<Member, UsenetError> {
    let sizes = try_join_all(parts.iter().map(|part| part.data.len(fetcher))).await?;
    let name = parts
        .first()
        .and_then(|part| base_name(&part.name).rsplit_once('.'))
        .map(|(stem, _)| stem.to_owned())
        .ok_or(UsenetError::NoVideo)?;
    let wire = parts.iter().map(|part| part.wire).sum();
    let data = Data::join(
        parts
            .into_iter()
            .zip(&sizes)
            .map(|(part, &size)| (part.data, size, None)),
    )?;
    let size = data.len(fetcher).await?;
    Ok(Member {
        name,
        size,
        wire,
        data,
    })
}

fn resolve<'a>(
    fetcher: &'a Fetcher,
    keys: &'a Arc<Keyring>,
    archive: Archive,
    depth: u8,
) -> BoxFuture<'a, Result<Member, UsenetError>> {
    Box::pin(async move {
        let members = match archive {
            Archive::Video(mut video) => {
                video.size = video.data.len(fetcher).await?;
                return Ok(video);
            }
            Archive::Split(parts) => return join(fetcher, parts).await,
            Archive::Rar(volumes) => {
                let rar = Rar {
                    fetcher,
                    keys,
                    volumes,
                };
                if let Some(found) = rar.find().await? {
                    let (member, unproven) = rar.member(found).await?;
                    if unproven {
                        prove(fetcher, &member).await?;
                    }
                    return Ok(member);
                }
                if depth == 0 {
                    return Err(UsenetError::NoVideo);
                }
                let mut members = Vec::new();
                for found in rar.list().await? {
                    members.push(rar.member(found).await?.0);
                }
                members
            }
            Archive::Seven(mut parts) => {
                let data = match parts.len() {
                    1 => parts.remove(0).data,
                    _ => join(fetcher, parts).await?.data,
                };
                let listed = sevenz::members(fetcher, keys, &data).await?;
                let largest = listed
                    .iter()
                    .filter(|member| is_video(&member.name))
                    .max_by_key(|member| member.size);
                if let Some(video) = largest {
                    let data = video
                        .data
                        .clone()
                        .ok_or(UsenetError::UnsupportedArchive("compressed video"))?;
                    let member = Member {
                        name: video.name.clone(),
                        size: video.size,
                        wire: video.size,
                        data,
                    };
                    if video.encrypted {
                        prove(fetcher, &member).await?;
                    }
                    return Ok(member);
                }
                if depth == 0 {
                    return Err(UsenetError::NoVideo);
                }
                listed
                    .into_iter()
                    .filter_map(|member| {
                        Some(Member {
                            data: member.data?,
                            name: member.name,
                            size: member.size,
                            wire: member.size,
                        })
                    })
                    .collect()
            }
        };
        resolve(fetcher, keys, best_set(members)?, depth - 1).await
    })
}

impl Content {
    pub async fn open(
        fetcher: &Fetcher,
        files: Vec<NzbFile>,
        password: Option<String>,
    ) -> Result<Self, UsenetError> {
        let members = files
            .into_iter()
            .map(|file| Member {
                name: file.name.clone(),
                size: 0,
                wire: file.wire_size(),
                data: Data::file(Arc::new(RemoteFile::new(file))),
            })
            .collect();
        let keys = Arc::new(Keyring::new(password));
        let member = resolve(fetcher, &keys, best_set(members)?, DEPTH).await?;
        if member.size == 0 {
            return Err(bad("the video is empty"));
        }
        Ok(Self {
            name: base_name(&member.name).to_owned(),
            size: member.size,
            data: member.data,
        })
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
        if self.position >= content.size {
            return Err(bad("read past the end"));
        }
        let chunk = content
            .data
            .chunk(&self.fetcher, self.position, limit)
            .await?;
        self.read_ahead();
        self.position += chunk.len() as u64;
        Ok(chunk)
    }

    fn read_ahead(&mut self) {
        let settings = self.fetcher.settings;
        let affordable = settings.cache_bytes / 2 / self.fetcher.article_len().max(1);
        let count = settings.read_ahead.min(affordable);
        let mut upcoming = Vec::with_capacity(count);
        self.content
            .data
            .upcoming(Some(self.position), count, &mut upcoming);
        let mut window = HashMap::with_capacity(count);
        for id in upcoming {
            let pending = self
                .window
                .remove(&id)
                .unwrap_or_else(|| self.fetcher.request(&id, false));
            window.insert(id, pending);
        }
        self.window = window;
    }
}
