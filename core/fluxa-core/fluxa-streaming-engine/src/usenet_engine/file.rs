use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};

use super::UsenetError;
use super::fetch::{Article, Fetcher, Pending};
use super::nzb::NzbFile;

#[derive(Default)]
struct Layout {
    size: Option<u64>,
    known: BTreeMap<usize, (u64, u64)>,
}

pub struct RemoteFile {
    pub ids: Vec<Arc<str>>,
    prefix: Vec<u64>,
    layout: Mutex<Layout>,
}

fn bad(why: &str) -> UsenetError {
    UsenetError::BadArticle(why.to_owned())
}

impl RemoteFile {
    pub fn new(file: NzbFile) -> Self {
        let mut prefix = vec![0u64];
        let mut total = 0;
        for segment in &file.segments {
            total += segment.bytes;
            prefix.push(total);
        }
        Self {
            ids: file.segments.into_iter().map(|s| s.id.into()).collect(),
            prefix,
            layout: Mutex::default(),
        }
    }

    fn layout(&self) -> MutexGuard<'_, Layout> {
        self.layout.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn learn(&self, index: usize, article: &Article) -> Result<(u64, u64), UsenetError> {
        let (begin, end) = (article.begin, article.begin + article.data.len() as u64);
        let mut layout = self.layout();
        if layout.size.is_some_and(|size| size != article.file_size) {
            return Err(bad("articles disagree on the file size"));
        }
        let last = index + 1 == self.ids.len();
        if (index == 0 && begin != 0) || (last && end != article.file_size) {
            return Err(bad("file is incomplete"));
        }
        let before = layout.known.range(..index).next_back();
        let after = layout.known.range(index + 1..).next();
        let fits_before = before
            .is_none_or(|(&i, &(_, prior))| prior <= begin && (i + 1 != index || prior == begin));
        let fits_after =
            after.is_none_or(|(&i, &(next, _))| end <= next && (i != index + 1 || end == next));
        if !fits_before || !fits_after {
            return Err(bad("gap or overlap between articles"));
        }
        layout.size = Some(article.file_size);
        layout.known.insert(index, (begin, end));
        Ok((begin, end))
    }

    fn estimate(&self, offset: u64, mut low: usize, mut high: usize) -> usize {
        let layout = self.layout();
        let (mut from, mut to) = (0, layout.size.unwrap_or(0));
        for (&i, &(begin, end)) in &layout.known {
            if offset >= begin && offset < end {
                return i;
            }
            if end <= offset && i >= low {
                low = i + 1;
                from = end;
            }
            if begin > offset && i <= high && i > 0 {
                high = i - 1;
                to = begin;
                break;
            }
        }
        if low >= high || to <= from {
            return low.min(high);
        }
        let share = offset.saturating_sub(from) as f64 / (to - from) as f64;
        let span = self.prefix[high + 1] - self.prefix[low];
        let target = self.prefix[low] + (share * span as f64) as u64;
        let index = self
            .prefix
            .partition_point(|&p| p <= target)
            .saturating_sub(1);
        index.clamp(low, high)
    }

    pub async fn size(&self, fetcher: &Fetcher) -> Result<u64, UsenetError> {
        if let Some(size) = self.layout().size {
            return Ok(size);
        }
        let article = fetcher.request(&self.ids[0], true).article().await?;
        self.learn(0, &article)?;
        Ok(article.file_size)
    }

    pub async fn locate(
        &self,
        fetcher: &Fetcher,
        offset: u64,
    ) -> Result<(usize, Pending, Arc<Article>, u64), UsenetError> {
        if offset >= self.size(fetcher).await? {
            return Err(bad("read past the end of the file"));
        }
        let (mut low, mut high) = (0, self.ids.len() - 1);
        while low <= high {
            let index = self.estimate(offset, low, high);
            let mut pending = fetcher.request(&self.ids[index], true);
            let article = pending.article().await?;
            let (begin, end) = self.learn(index, &article)?;
            if offset < begin {
                let Some(below) = index.checked_sub(1) else {
                    break;
                };
                high = below;
            } else if offset >= end {
                low = index + 1;
            } else {
                return Ok((index, pending, article, offset - begin));
            }
        }
        Err(bad("no article covers the requested offset"))
    }

    pub async fn read(
        &self,
        fetcher: &Fetcher,
        mut offset: u64,
        len: usize,
    ) -> Result<Vec<u8>, UsenetError> {
        let mut out = Vec::with_capacity(len);
        while out.len() < len {
            let (_, _, article, skip) = self.locate(fetcher, offset).await?;
            let chunk = &article.data[skip as usize..];
            let chunk = &chunk[..chunk.len().min(len - out.len())];
            out.extend_from_slice(chunk);
            offset += chunk.len() as u64;
        }
        Ok(out)
    }
}
