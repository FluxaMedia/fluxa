use crate::*;

pub(crate) const MAX_ARTWORK_SIDE: u32 = 1536;
const MIPMAPPED_ARTWORK_SIDE: usize = 256;

use super::texture::{ArtworkTexture, Pixels, Uploader};
use fluxa_artwork::total_memory_kb;

fn artwork_options(image: &fluxa_ui::gfx::ColorImage, animated: bool) -> fluxa_ui::gfx::TextureOptions {
    if animated || image.size[0].max(image.size[1]) > MIPMAPPED_ARTWORK_SIDE {
        return fluxa_ui::gfx::TextureOptions::LINEAR;
    }
    fluxa_ui::gfx::TextureOptions::MIPMAPPED
}
// Android uses the same initial-document prefetch contract as desktop. This
// is still bounded, but avoids evicting visible cards while the remaining
// shelves finish decoding.
const MAX_WAITING_UPLOADS: usize = 8;
const UPLOAD_BYTES: usize = 2 * 1024 * 1024;
const LOW_MEMORY_UPLOAD_BYTES: usize = 384 * 1024;
const LONGEST_HOLD: Duration = Duration::from_millis(600);
const MIN_ARTWORK_TEXTURES: usize = 128;
const MAX_ARTWORK_TEXTURES: usize = 1024;
const MIN_DECODED_BYTES: usize = 16 * 1024 * 1024;
const MAX_DECODED_BYTES: usize = 384 * 1024 * 1024;
const MAX_IDLE_ANIMATION_BYTES: usize = 48 * 1024 * 1024;
const MIN_REEL_BYTES: usize = 32 * 1024 * 1024;
const MAX_REEL_BYTES: usize = 192 * 1024 * 1024;
const TILES_TOGETHER: Duration = Duration::from_millis(8);
const TEXTURE_MEMORY_SHARE: u64 = 10;
const MAX_ARTWORK_TEXTURE_BYTES: u64 = 512 * 1024 * 1024;
const LOW_MEMORY_DECODED_SHARE: u64 = 7;

fn pixels(prepared: &mut fluxa_artwork::PreparedArtwork) -> (Pixels, u32, u32) {
    let packed = prepared.packed.take();
    let (width, height) = packed.as_ref().map_or_else(
        || (prepared.image.width(), prepared.image.height()),
        |packed| (packed.width, packed.height),
    );
    let raw = std::mem::replace(&mut prepared.image, image::RgbaImage::new(0, 0)).into_raw();
    let image = match packed {
        Some(packed) => Pixels::Packed(packed),
        None => Pixels::Color(Arc::new(color_image(
            [width as usize, height as usize],
            raw,
        ))),
    };
    (image, width, height)
}

fn color_image(size: [usize; 2], raw: Vec<u8>) -> fluxa_ui::gfx::ColorImage {
    let pixels =
        bytemuck::try_cast_vec(raw).unwrap_or_else(|(_, raw)| bytemuck::cast_slice(&raw).to_vec());
    fluxa_ui::gfx::ColorImage::new(size, pixels)
}

fn decoded_budget(total_kb: Option<u64>) -> usize {
    total_kb
        .map_or(MIN_DECODED_BYTES, |kb| (kb * 1024 / 64) as usize)
        .clamp(MIN_DECODED_BYTES, MAX_DECODED_BYTES)
}

fn low_memory_decoded_budget(total_kb: Option<u64>) -> usize {
    total_kb
        .map_or(MIN_DECODED_BYTES, |kb| {
            (kb * 1024 / LOW_MEMORY_DECODED_SHARE) as usize
        })
        .clamp(MIN_DECODED_BYTES, MAX_DECODED_BYTES)
}

fn texture_cap(total_kb: Option<u64>) -> usize {
    total_kb
        .map_or(MIN_ARTWORK_TEXTURES, |kb| {
            (kb / (1024 * 1024) * 64) as usize
        })
        .clamp(MIN_ARTWORK_TEXTURES, MAX_ARTWORK_TEXTURES)
}

fn texture_byte_budget(total_kb: Option<u64>) -> u64 {
    total_kb.map_or(MAX_ARTWORK_TEXTURE_BYTES, |kb| {
        (kb * 1024 / TEXTURE_MEMORY_SHARE).min(MAX_ARTWORK_TEXTURE_BYTES)
    })
}

struct ImageWeight;

impl clru::WeightScale<String, Pixels> for ImageWeight {
    fn weight(&self, _key: &String, image: &Pixels) -> usize {
        image.bytes()
    }
}

type DecodedCache =
    clru::CLruCache<String, Pixels, std::collections::hash_map::RandomState, ImageWeight>;

struct ConvertedArtwork {
    source_url: String,
    target_size: [u32; 2],
    animation_requested: bool,
    animation_source: Option<fluxa_artwork::stream::MediaSource>,
    width: u32,
    height: u32,
    image: Pixels,
    transparent_ratio: f32,
    tones: [[u8; 3]; 2],
    focus: std::sync::Arc<fluxa_artwork::Framing>,
    frost: std::sync::Arc<[u8]>,
}

#[derive(Clone, Copy)]
struct TextureUse {
    last: u64,
    frame: Option<u64>,
}

pub(crate) struct ArtworkLoader {
    converted: std::collections::VecDeque<ConvertedArtwork>,
    held_since: Option<Instant>,
    pub(crate) fetcher: ArtworkFetcher,
    textures: HashMap<String, ArtworkTexture>,
    pub(crate) uploader: Option<Uploader>,
    emoji: HashMap<String, Option<fluxa_ui::gfx::TextureHandle>>,
    emoji_pending: Vec<String>,
    animations: HashMap<String, ArtworkAnimation>,
    animation_checked: HashSet<String>,
    active_animations: HashSet<String>,
    animation_slots: HashSet<String>,
    animation_inflight: HashSet<String>,
    latest_keys: HashMap<String, String>,
    uses: HashMap<fluxa_ui::gfx::TextureId, TextureUse, fluxa_ui::FastBuild>,
    decoded: DecodedCache,
    backdrop: Option<(String, String, [u32; 2])>,
    context: Option<fluxa_ui::gfx::Context>,
    frame: u64,
    transparent_pixel_ratio: HashMap<String, f32>,
    pub(crate) tones: HashMap<String, [[u8; 3]; 2]>,
    focus: HashMap<String, std::sync::Arc<fluxa_artwork::Framing>>,
    frost: HashMap<String, std::sync::Arc<[u8]>>,
    frosted: HashMap<String, fluxa_ui::gfx::TextureHandle>,
    wash: Option<super::wash::Wash>,
    access_counter: u64,
    disabled: bool,
}

pub(crate) struct ArtworkAnimation {
    source: fluxa_artwork::stream::MediaSource,
    target_size: [u32; 2],
    size: [u32; 2],
    stream: Option<AnimationStream>,
    reel: Reel,
}

struct AnimationStream {
    frames: std::sync::mpsc::Receiver<AnimationFrame>,
    next_frame_at: Instant,
}

struct AnimationFrame {
    image: Arc<fluxa_ui::gfx::ColorImage>,
    duration: Duration,
    restarted: bool,
}

#[derive(Default)]
struct Reel {
    frames: Vec<AnimationFrame>,
    bytes: usize,
    state: ReelState,
}

#[derive(Default, Clone, Copy, PartialEq)]
enum ReelState {
    #[default]
    Recording,
    Playing(usize),
    TooLong,
}

impl Reel {
    fn blank(source: &fluxa_artwork::stream::MediaSource) -> Self {
        Self {
            state: match source {
                fluxa_artwork::stream::MediaSource::Bytes(_) => ReelState::Recording,
                fluxa_artwork::stream::MediaSource::Video(_) => ReelState::TooLong,
            },
            ..Default::default()
        }
    }

    fn complete(&self) -> bool {
        matches!(self.state, ReelState::Playing(_))
    }

    fn keep(&mut self, frame: &AnimationFrame, free: usize) {
        if self.state != ReelState::Recording {
            return;
        }
        if frame.restarted {
            self.state = ReelState::Playing(1 % self.frames.len().max(1));
            return;
        }
        let bytes = frame.image.pixels.len() * 4;
        if bytes > free {
            *self = Self {
                state: ReelState::TooLong,
                ..Default::default()
            };
            return;
        }
        self.bytes += bytes;
        self.frames.push(AnimationFrame {
            image: frame.image.clone(),
            ..*frame
        });
    }

    fn play(&mut self) -> Option<AnimationFrame> {
        let ReelState::Playing(at) = &mut self.state else {
            return None;
        };
        let frame = &self.frames[*at];
        *at = (*at + 1) % self.frames.len();
        Some(AnimationFrame {
            image: frame.image.clone(),
            ..*frame
        })
    }
}

fn reel_budget(total_kb: Option<u64>) -> usize {
    if fluxa_artwork::low_memory() {
        return 0;
    }
    total_kb.map_or(MIN_REEL_BYTES, |kb| (kb * 1024 / 128) as usize).clamp(MIN_REEL_BYTES, MAX_REEL_BYTES)
}

#[cfg(not(target_arch = "wasm32"))]
struct VideoClip(fluxa_mpv::MpvClip);

#[cfg(not(target_arch = "wasm32"))]
impl VideoClip {
    fn open(
        url: &str,
        target_size: [u32; 2],
    ) -> Result<fluxa_artwork::stream::FrameStream, String> {
        let clip = fluxa_mpv::MpvClip::open(url, target_size)?;
        Ok(fluxa_artwork::stream::FrameStream::from_decoder(
            Box::new(Self(clip)),
            target_size,
        ))
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl fluxa_artwork::stream::FrameDecoder for VideoClip {
    fn next(&mut self) -> Result<Option<fluxa_artwork::stream::StreamFrame>, String> {
        let frame = self.0.next_frame()?;
        let image = image::RgbaImage::from_raw(frame.size[0], frame.size[1], frame.rgba)
            .ok_or_else(|| "video frame had an invalid size".to_owned())?;
        Ok(Some(fluxa_artwork::stream::StreamFrame {
            image,
            duration: frame.duration,
        }))
    }

    fn rewind(&mut self) -> Result<(), String> {
        Ok(())
    }
}

impl AnimationStream {
    fn recorded() -> Self {
        Self {
            frames: std::sync::mpsc::sync_channel(0).1,
            next_frame_at: Instant::now(),
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn spawn(source: fluxa_artwork::stream::MediaSource, target_size: [u32; 2]) -> Self {
        let (sender, frames) = std::sync::mpsc::sync_channel(2);
        let _ = std::thread::Builder::new()
            .name("fluxa-animation".into())
            .spawn(move || {
                fluxa_artwork::lower_thread_priority();
                let opened = match source {
                    fluxa_artwork::stream::MediaSource::Bytes(bytes) => {
                        fluxa_artwork::stream::FrameStream::open(bytes, target_size)
                    }
                    fluxa_artwork::stream::MediaSource::Video(url) => {
                        VideoClip::open(&url, target_size).map(Some)
                    }
                };
                let Ok(Some(mut stream)) = opened else {
                    return;
                };
                while let Ok(frame) = stream.next_frame() {
                    let size = [frame.image.width() as usize, frame.image.height() as usize];
                    let frame = AnimationFrame {
                        image: Arc::new(color_image(size, frame.image.into_raw())),
                        duration: frame.duration,
                        restarted: stream.restarted(),
                    };
                    if sender.send(frame).is_err() {
                        break;
                    }
                }
            });
        Self {
            frames,
            next_frame_at: Instant::now(),
        }
    }

    #[cfg(target_arch = "wasm32")]
    fn spawn(_source: fluxa_artwork::stream::MediaSource, _target_size: [u32; 2]) -> Self {
        let (_, frames) = std::sync::mpsc::sync_channel(1);
        Self {
            frames,
            next_frame_at: Instant::now(),
        }
    }
}

impl ArtworkLoader {
    pub(crate) fn new(cache_dir: Option<PathBuf>) -> Self {
        let low_memory = fluxa_artwork::low_memory();
        let workers = std::thread::available_parallelism()
            .map_or(2, |cores| cores.get() / 2)
            .clamp(2, 4);
        Self {
            fetcher: ArtworkFetcher::new(cache_dir, workers),
            textures: HashMap::new(),
            uploader: None,
            emoji: HashMap::new(),
            emoji_pending: Vec::new(),
            animations: HashMap::new(),
            animation_checked: HashSet::new(),
            converted: std::collections::VecDeque::new(),
            held_since: None,
            active_animations: HashSet::new(),
            animation_slots: HashSet::new(),
            animation_inflight: HashSet::new(),
            latest_keys: HashMap::new(),
            uses: HashMap::default(),
            backdrop: None,
            decoded: DecodedCache::with_config(
                clru::CLruCacheConfig::new(
                    std::num::NonZeroUsize::new(if low_memory {
                        low_memory_decoded_budget(total_memory_kb())
                    } else {
                        decoded_budget(total_memory_kb())
                    })
                    .unwrap(),
                )
                .with_scale(ImageWeight),
            ),
            context: None,
            frame: 0,
            transparent_pixel_ratio: HashMap::new(),
            tones: HashMap::new(),
            focus: HashMap::new(),
            frost: HashMap::new(),
            frosted: HashMap::new(),
            wash: None,
            access_counter: 0,
            disabled: std::env::var_os("FLUXA_NATIVE_DISABLE_ARTWORK").is_some(),
        }
    }

    pub(crate) fn emoji(&mut self, cluster: &str) -> Option<fluxa_ui::gfx::TextureId> {
        match self.emoji.get(cluster) {
            Some(texture) => texture.as_ref().map(|texture| texture.id()),
            None => {
                if !self.emoji_pending.iter().any(|pending| pending == cluster) {
                    self.emoji_pending.push(cluster.to_owned());
                }
                None
            }
        }
    }

    fn rasterize_emoji(&mut self, context: &fluxa_ui::gfx::Context) {
        let Some(rasterize) = crate::EMOJI_RASTERIZER.get() else {
            return;
        };
        let pending = std::mem::take(&mut self.emoji_pending);
        if !pending.is_empty() {
            context.request_repaint();
        }
        for cluster in pending {
            let texture = rasterize(&cluster, 96).map(|(width, height, rgba)| {
                let image = fluxa_ui::gfx::ColorImage::from_rgba_unmultiplied(
                    [width as usize, height as usize],
                    &rgba,
                );
                context.load_texture(
                    image,
                    fluxa_ui::gfx::TextureOptions::LINEAR,
                )
            });
            self.emoji.insert(cluster, texture);
        }
    }

    pub(crate) fn poll(&mut self, context: &fluxa_ui::gfx::Context, gate: impl FnOnce()) {
        self.context.get_or_insert_with(|| context.clone());
        self.rasterize_emoji(context);
        self.ingest(context, gate);
        self.advance_animations(context);
        if let Some(wash) = &mut self.wash {
            wash.advance(context);
        }
    }

    pub(crate) fn hold_uploads(&mut self, moving: bool) {
        self.held_since = moving.then(|| self.held_since.unwrap_or_else(Instant::now));
    }

    fn uploads_held(&mut self) -> bool {
        let Some(since) = self.held_since else {
            return false;
        };
        if since.elapsed() < LONGEST_HOLD {
            return true;
        }
        self.held_since = Some(Instant::now());
        false
    }

    fn is_backdrop(&self, key: &str) -> bool {
        self.backdrop.as_ref().is_some_and(|(wanted, ..)| wanted == key)
    }

    pub(crate) fn backdrop_loading(&self) -> bool {
        self.backdrop.as_ref().is_some_and(|(key, url, size)| {
            !self.textures.contains_key(key) && !self.failed(url, *size)
        })
    }

    fn keep(&mut self, mut prepared: fluxa_artwork::PreparedArtwork) {
        let key = fluxa_artwork::request_key(&prepared.source_url, prepared.target_size);
        let (image, ..) = pixels(&mut prepared);
        self.transparent_pixel_ratio
            .insert(key.clone(), prepared.transparent_ratio);
        self.tones.insert(key.clone(), prepared.tones);
        self.focus.insert(key.clone(), prepared.focus);
        self.frost.insert(key.clone(), prepared.frost);
        let _ = self.decoded.put_with_weight(key, image);
    }

    pub(crate) fn ingest(&mut self, context: &fluxa_ui::gfx::Context, gate: impl FnOnce()) -> bool {
        let budget = if self.uploads_held() {
            0
        } else if fluxa_artwork::low_memory() {
            LOW_MEMORY_UPLOAD_BYTES
        } else {
            UPLOAD_BYTES
        };
        let room = MAX_WAITING_UPLOADS.saturating_sub(self.converted.len());
        for mut prepared in self.fetcher.poll(room) {
            if prepared.prefetch && prepared.animation_source.is_none() {
                self.keep(prepared);
                continue;
            }
            let animation_source = prepared.animation_source.take();
            let (image, width, height) = pixels(&mut prepared);
            let key = fluxa_artwork::request_key(&prepared.source_url, prepared.target_size);
            let slot = if self.is_backdrop(&key) {
                0
            } else {
                self.converted.len()
            };
            self.converted.insert(slot, ConvertedArtwork {
                source_url: prepared.source_url,
                target_size: prepared.target_size,
                animation_requested: prepared.animation_requested,
                animation_source,
                width,
                height,
                image,
                transparent_ratio: prepared.transparent_ratio,
                tones: prepared.tones,
                focus: prepared.focus,
                frost: prepared.frost,
            });
        }
        let mut ready = Vec::new();
        let mut uploading = 0;
        while let Some(next) = self.converted.front() {
            let backdrop = self.is_backdrop(&fluxa_artwork::request_key(
                &next.source_url,
                next.target_size,
            ));
            if uploading >= budget && !backdrop {
                break;
            }
            let Some(converted) = self.converted.pop_front() else {
                break;
            };
            uploading += converted.image.bytes();
            ready.push(converted);
        }
        let arrived = !ready.is_empty();
        if arrived {
            gate();
        }
        for converted in ready {
            let url = converted.source_url;
            let target_size = converted.target_size;
            let animation_requested = converted.animation_requested;
            let (width, height) = (converted.width, converted.height);
            let base_key = fluxa_artwork::request_key(&url, target_size);
            if animation_requested {
                self.animation_inflight
                    .remove(&format!("{base_key}#animated"));
            }
            let animated = converted.animation_source.is_some();
            let key = if animated {
                format!("{base_key}#animated")
            } else {
                base_key.clone()
            };
            if animation_requested && !animated {
                self.animation_checked
                    .insert(format!("{base_key}#animated"));
            }
            // Artwork is premultiplied before upload. Passing it through the
            // straight-alpha constructor applies alpha a second time and
            // creates the dark/bright fringe visible around transparent logos.
            let max_side = context.input(|input| input.max_texture_side) as u32;
            if width > max_side || height > max_side {
                host_log(format!(
                    "Artwork skipped: {width}x{height} exceeds {max_side}"
                ));
                continue;
            }
            let transparent_ratio = converted.transparent_ratio;
            let tones = converted.tones;
            let focus = converted.focus;
            let frost = converted.frost;
            let image = converted.image;
            if !animated {
                self.transparent_pixel_ratio
                    .insert(key.clone(), transparent_ratio);
                self.tones.insert(key.clone(), tones);
                self.focus.insert(key.clone(), focus);
                self.frost.insert(key.clone(), frost);
                if !fluxa_artwork::low_memory() {
                    let _ = self.decoded.put_with_weight(key.clone(), image.clone());
                }
            }
            let Some(texture) = self.create_texture(context, &key, image, animated) else {
                continue;
            };
            if !animated {
                self.latest_keys.insert(url, key.clone());
            } else {
                self.animation_checked.insert(key.clone());
            }
            self.access_counter = self.access_counter.wrapping_add(1);
            if let Some(replaced) = self.textures.get(&key) {
                self.uses.remove(&replaced.id());
            }
            self.uses.insert(texture.id(), TextureUse { last: self.access_counter, frame: None });
            self.textures.insert(key.clone(), texture);
            if let Some(source) = converted.animation_source {
                if fluxa_artwork::low_memory() {
                    let stale = self
                        .animations
                        .keys()
                        .filter(|other| **other != key)
                        .cloned()
                        .collect::<Vec<_>>();
                    for other in stale {
                        self.evict(&other);
                    }
                }
                let reel = Reel::blank(&source);
                self.animations.insert(
                    key,
                    ArtworkAnimation {
                        source,
                        target_size,
                        size: [width, height],
                        stream: None,
                        reel,
                    },
                );
            }
            while self.over_texture_budget() {
                let Some(oldest) = self.oldest_idle(|_| true) else {
                    break;
                };
                self.evict(&oldest);
            }
            self.evict_idle_animations();
            let (static_bytes, animation_bytes) = self.resident_bytes();
            if animated {
                host_log(format!(
                    "Artwork resident: static {:.1}MB in {} textures, animations {:.1}MB in {}",
                    static_bytes as f64 / 1048576.0,
                    self.textures.len() - self.animations.len(),
                    animation_bytes as f64 / 1048576.0,
                    self.animations.len(),
                ));
            }
            context.request_repaint();
        }
        arrived
    }

    fn advance_animations(&mut self, context: &fluxa_ui::gfx::Context) {
        let now = Instant::now();
        let active = std::mem::take(&mut self.active_animations);
        for (key, animation) in &mut self.animations {
            if !active.contains(key) {
                animation.stream = None;
                if !animation.reel.complete() {
                    animation.reel = Reel::blank(&animation.source);
                }
            }
        }
        let mut free = self.free_reel_bytes(&active);
        let mut next_frame_in = None;
        for key in &active {
            let Some(animation) = self.animations.get_mut(key) else {
                continue;
            };
            let Some(stream) = animation.stream.as_mut() else {
                continue;
            };
            if now + TILES_TOGETHER >= stream.next_frame_at {
                let recorded = animation.reel.play();
                let replayed = recorded.is_some();
                if let Some(frame) = recorded.or_else(|| stream.frames.try_recv().ok()) {
                    let behind = now.saturating_duration_since(stream.next_frame_at);
                    let base = if behind > frame.duration * 2 {
                        now
                    } else {
                        stream.next_frame_at
                    };
                    stream.next_frame_at = base + frame.duration;
                    if !replayed {
                        let before = animation.reel.bytes;
                        animation.reel.keep(&frame, free);
                        free = (free + before).saturating_sub(animation.reel.bytes);
                        if animation.reel.complete() {
                            stream.frames = AnimationStream::recorded().frames;
                        }
                    }
                    if let Some(ArtworkTexture::Managed(texture)) = self.textures.get_mut(key) {
                        animation.size = frame.image.size.map(|side| side as u32);
                        texture.set(frame.image, fluxa_ui::gfx::TextureOptions::LINEAR);
                    }
                }
            }
            let wait = if now >= stream.next_frame_at {
                Duration::from_millis(4)
            } else {
                stream.next_frame_at - now
            };
            next_frame_in = Some(next_frame_in.map_or(wait, |current: Duration| current.min(wait)));
        }
        self.active_animations = active;
        if let Some(wait) = next_frame_in {
            context.request_repaint_after(wait.max(Duration::from_millis(1)));
        }
    }

    fn free_reel_bytes(&mut self, active: &HashSet<String>) -> usize {
        let budget = reel_budget(total_memory_kb());
        let mut held = self.animations.values().map(|animation| animation.reel.bytes).sum::<usize>();
        while held + budget / 8 > budget {
            let used = |key: &String| {
                let texture = self.textures.get(key)?;
                self.uses.get(&texture.id()).map(|used| used.last)
            };
            let Some(idle) = self
                .animations
                .iter()
                .filter(|(key, animation)| !active.contains(*key) && !animation.reel.frames.is_empty())
                .min_by_key(|(key, _)| used(key))
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            if let Some(animation) = self.animations.get_mut(&idle) {
                held -= animation.reel.bytes;
                animation.reel = Reel::blank(&animation.source);
            }
        }
        budget.saturating_sub(held)
    }

    pub(crate) fn resident_bytes(&self) -> (usize, usize) {
        let mut totals = (0, 0);
        for (key, texture) in &self.textures {
            let bytes = texture.bytes();
            if self.animations.contains_key(key) {
                totals.1 += bytes;
            } else {
                totals.0 += bytes;
            }
        }
        totals
    }

    fn over_texture_budget(&self) -> bool {
        let count_cap = (!fluxa_artwork::low_memory()).then(|| texture_cap(total_memory_kb()));
        count_cap.is_some_and(|cap| self.textures.len() > cap)
            || self.resident_bytes().0 as u64 > texture_byte_budget(total_memory_kb())
    }

    fn oldest_idle(&self, wanted: impl Fn(&String) -> bool) -> Option<String> {
        self.textures
            .iter()
            .filter(|(key, _)| wanted(key))
            .map(|(key, texture)| (key, self.uses.get(&texture.id())))
            .filter(|(_, used)| {
                used.and_then(|used| used.frame)
                    .is_none_or(|frame| frame + 1 < self.frame)
            })
            .min_by_key(|(_, used)| used.map_or(0, |used| used.last))
            .map(|(key, _)| key.clone())
    }

    fn evict(&mut self, key: &str) {
        if let Some(texture) = self.textures.remove(key) {
            self.uses.remove(&texture.id());
        }
        self.animations.remove(key);
        self.animation_checked.remove(key);
    }

    pub(crate) fn mark_used(&mut self, id: fluxa_ui::gfx::TextureId) -> bool {
        let Some(used) = self.uses.get_mut(&id) else {
            return false;
        };
        self.access_counter = self.access_counter.wrapping_add(1);
        *used = TextureUse { last: self.access_counter, frame: Some(self.frame) };
        true
    }

    fn evict_idle_animations(&mut self) {
        let budget = if fluxa_artwork::low_memory() {
            MAX_IDLE_ANIMATION_BYTES / 4
        } else {
            MAX_IDLE_ANIMATION_BYTES
        };
        while self.resident_bytes().1 > budget {
            let Some(oldest) = self.oldest_idle(|key| {
                self.animations.contains_key(key) && !self.active_animations.contains(key)
            }) else {
                break;
            };
            self.evict(&oldest);
        }
    }

    pub(crate) fn converting(&self) -> bool {
        !self.converted.is_empty()
    }

    pub(crate) fn next_animation_frame(&self) -> Option<Instant> {
        self.active_animations
            .iter()
            .filter_map(|key| self.animations.get(key)?.stream.as_ref())
            .map(|stream| stream.next_frame_at)
            .min()
    }

    pub(crate) fn begin_frame(&mut self) {
        self.frame = self.frame.wrapping_add(1);
        self.active_animations.clear();
        self.animation_slots.clear();
    }

    pub(crate) fn animated_texture_for_priority(
        &mut self,
        url: Option<&str>,
        target_size: [u32; 2],
        priority: ArtworkFetchPriority,
    ) -> Option<AnimatedTexture> {
        if self.disabled {
            return None;
        }
        let target_size = fluxa_artwork::bounded_target([
            target_size[0].min(MAX_ARTWORK_SIDE),
            target_size[1].min(MAX_ARTWORK_SIDE),
        ]);
        let source_url = fluxa_artwork::normalize_url(url?)?;
        let base_key = fluxa_artwork::request_key(&source_url, target_size);
        let key = format!("{base_key}#animated");
        if self.animation_checked.contains(&key) && !self.animations.contains_key(&key) {
            return None;
        }
        if !self.animation_slots.contains(&key) {
            if self
                .fetcher
                .animated_request_is_backing_off(&source_url, target_size)
            {
                self.animation_inflight.remove(&key);
                return None;
            }
            self.animation_slots.insert(key.clone());
        }
        self.access_counter = self.access_counter.wrapping_add(1);
        if let Some(texture) = self.textures.get(&key) {
            self.uses.insert(texture.id(), TextureUse { last: self.access_counter, frame: Some(self.frame) });
        }
        if let Some(animation) = self.animations.get_mut(&key) {
            if animation.stream.is_none() {
                animation.stream = Some(if animation.reel.complete() {
                    AnimationStream::recorded()
                } else {
                    AnimationStream::spawn(animation.source.clone(), animation.target_size)
                });
            }
            let size = animation.size;
            let texture = self.textures.get(&key)?;
            self.active_animations.insert(key.clone());
            return Some(AnimatedTexture {
                texture: texture.id(),
                uv: fluxa_geom::Rect::from_min_max(fluxa_geom::pos2(0.0, 0.0), fluxa_geom::pos2(1.0, 1.0)),
                image_size: size,
            });
        }
        if self.animation_checked.contains(&key) || !self.animation_inflight.insert(key) {
            return None;
        }
        let _ = self
            .fetcher
            .request_animated(Some(&source_url), target_size, priority);
        None
    }

    pub(crate) fn media_texture_for_priority(
        &mut self,
        url: Option<&str>,
        target_size: [u32; 2],
        priority: ArtworkFetchPriority,
    ) -> Option<AnimatedTexture> {
        if let Some(animated) = self.animated_texture_for_priority(url, target_size, priority) {
            return Some(animated);
        }
        let source_url = fluxa_artwork::normalize_url(url?)?;
        let bounded = fluxa_artwork::bounded_target([
            target_size[0].min(MAX_ARTWORK_SIDE),
            target_size[1].min(MAX_ARTWORK_SIDE),
        ]);
        let key = format!(
            "{}#animated",
            fluxa_artwork::request_key(&source_url, bounded)
        );
        if !self.animation_checked.contains(&key) {
            return None;
        }
        let texture = self.texture_for_priority(Some(&source_url), target_size, priority)?;
        Some(AnimatedTexture {
            texture,
            uv: fluxa_geom::Rect::from_min_max(fluxa_geom::pos2(0.0, 0.0), fluxa_geom::pos2(1.0, 1.0)),
            image_size: self.size(Some(&source_url))?,
        })
    }

    pub(crate) fn prefetch_animated_for_priority(
        &mut self,
        url: Option<&str>,
        target_size: [u32; 2],
    ) {
        if self.disabled || fluxa_artwork::low_memory() {
            return;
        }
        let target_size = fluxa_artwork::bounded_target([
            target_size[0].min(MAX_ARTWORK_SIDE),
            target_size[1].min(MAX_ARTWORK_SIDE),
        ]);
        let Some(source_url) = url.and_then(fluxa_artwork::normalize_url) else {
            return;
        };
        let key = format!(
            "{}#animated",
            fluxa_artwork::request_key(&source_url, target_size)
        );
        if self.textures.contains_key(&key)
            || self
                .fetcher
                .animated_request_is_backing_off(&source_url, target_size)
        {
            return;
        }
        let _ = self
            .fetcher
            .prefetch_animated(Some(&source_url), target_size);
    }

    fn upload(
        &mut self,
        context: &fluxa_ui::gfx::Context,
        url: String,
        key: String,
        image: Pixels,
    ) -> Option<fluxa_ui::gfx::TextureId> {
        let texture = self.create_texture(context, &key, image, false)?;
        let id = texture.id();
        self.latest_keys.insert(url, key.clone());
        self.uses.insert(id, TextureUse { last: self.access_counter, frame: Some(self.frame) });
        self.textures.insert(key, texture);
        Some(id)
    }

    fn create_texture(
        &self,
        context: &fluxa_ui::gfx::Context,
        key: &str,
        image: Pixels,
        animated: bool,
    ) -> Option<ArtworkTexture> {
        match image {
            Pixels::Color(image) => {
                let options = artwork_options(&image, animated);
                Some(ArtworkTexture::Managed(context.load_texture(
                    image,
                    options,
                )))
            }
            Pixels::Packed(packed) => self
                .uploader
                .as_ref()
                .map(|uploader| ArtworkTexture::Packed(uploader.upload(&packed))),
        }
    }

    pub(crate) fn texture(&mut self, url: Option<&str>) -> Option<fluxa_ui::gfx::TextureId> {
        self.texture_for_priority(url, [MAX_ARTWORK_SIDE; 2], ArtworkFetchPriority::Visible)
    }

    pub(crate) fn texture_for_priority(
        &mut self,
        url: Option<&str>,
        target_size: [u32; 2],
        priority: ArtworkFetchPriority,
    ) -> Option<fluxa_ui::gfx::TextureId> {
        if self.disabled {
            return None;
        }
        let target_size = fluxa_artwork::bounded_target([
            target_size[0].min(MAX_ARTWORK_SIDE),
            target_size[1].min(MAX_ARTWORK_SIDE),
        ]);
        let url = fluxa_artwork::normalize_url(url?)?;
        let key = fluxa_artwork::request_key(&url, target_size);
        self.access_counter = self.access_counter.wrapping_add(1);
        if let Some(texture) = self.textures.get(&key) {
            if priority != ArtworkFetchPriority::Prefetch {
                self.uses.insert(texture.id(), TextureUse { last: self.access_counter, frame: Some(self.frame) });
            }
            return Some(texture.id());
        }
        if priority == ArtworkFetchPriority::Hero {
            self.backdrop = Some((key.clone(), url.clone(), target_size));
        }
        if let Some(at) = self
            .converted
            .iter()
            .position(|waiting| waiting.target_size == target_size && waiting.source_url == url)
        {
            if priority == ArtworkFetchPriority::Hero {
                self.converted.swap(0, at);
            }
            return None;
        }
        if priority == ArtworkFetchPriority::Prefetch {
            if self.decoded.contains(&key) {
                return None;
            }
        } else {
            if let Some(context) = self.context.clone()
                && let Some(image) = if fluxa_artwork::low_memory() {
                    self.decoded.pop(&key)
                } else {
                    self.decoded.get(&key).cloned()
                }
            {
                return self.upload(&context, url, key, image);
            }
        }
        let _ = self.fetcher.request(Some(&url), target_size, priority);
        None
    }

    pub(crate) fn failed(&self, url: &str, target_size: [u32; 2]) -> bool {
        self.fetcher.request_is_backing_off(
            url,
            [
                target_size[0].min(MAX_ARTWORK_SIDE),
                target_size[1].min(MAX_ARTWORK_SIDE),
            ],
        )
    }

    pub(crate) fn size(&self, url: Option<&str>) -> Option<[u32; 2]> {
        let url = fluxa_artwork::normalize_url(url?)?;
        self.latest_keys
            .get(&url)
            .and_then(|key| self.textures.get(key))
            .map(|texture| texture.size().map(|side| side as u32))
    }

    pub(crate) fn opaque(&self, url: Option<&str>) -> bool {
        url.and_then(fluxa_artwork::normalize_url)
            .and_then(|url| self.latest_keys.get(&url))
            .filter(|key| self.textures.contains_key(*key))
            .and_then(|key| self.transparent_pixel_ratio.get(key))
            .is_some_and(|ratio| *ratio <= 0.0)
    }

    pub(crate) fn tones(&self, url: Option<&str>) -> Option<[[u8; 3]; 2]> {
        let url = fluxa_artwork::normalize_url(url?)?;
        self.latest_keys
            .get(&url)
            .and_then(|key| self.tones.get(key))
            .copied()
    }

    pub(crate) fn frosted(&mut self, url: Option<&str>) -> Option<fluxa_ui::gfx::TextureId> {
        let url = fluxa_artwork::normalize_url(url?)?;
        let key = self.latest_keys.get(&url)?;
        if let Some(texture) = self.frosted.get(key) {
            return Some(texture.id());
        }
        let pixels = self.frost.get(key)?;
        let [width, height] = fluxa_artwork::FROST_SIZE.map(|side| side as usize);
        let image = fluxa_ui::gfx::ColorImage::from_rgba_premultiplied([width, height], pixels);
        let texture = self.context.as_ref()?.load_texture(image, fluxa_ui::gfx::TextureOptions::LINEAR);
        let id = texture.id();
        self.frosted.insert(key.clone(), texture);
        Some(id)
    }

    pub(crate) fn wash(&mut self, url: Option<&str>, seconds: f32) -> Option<fluxa_ui::gfx::TextureId> {
        let key = url
            .and_then(fluxa_artwork::normalize_url)
            .and_then(|url| self.latest_keys.get(&url))
            .cloned();
        let waiting = url.is_some() && key.as_ref().is_none_or(|key| !self.frost.contains_key(key));
        if let Some(wash) = &self.wash
            && (waiting || wash.shows(key.as_ref()))
        {
            return Some(wash.id());
        }
        let key = key.filter(|_| !waiting);
        let pixels = match key.as_ref().and_then(|key| self.frost.get(key)) {
            Some(frost) => fluxa_artwork::wash(frost),
            None => fluxa_artwork::neutral_wash(),
        };
        let context = self.context.clone()?;
        match &mut self.wash {
            Some(wash) => {
                wash.turn(key, pixels, seconds);
                context.request_repaint();
            }
            None => self.wash = Some(super::wash::Wash::new(&context, key, pixels)),
        }
        self.wash.as_ref().map(super::wash::Wash::id)
    }

    pub(crate) fn focus(&self, url: Option<&str>) -> Option<std::sync::Arc<fluxa_artwork::Framing>> {
        let url = fluxa_artwork::normalize_url(url?)?;
        self.latest_keys
            .get(&url)
            .and_then(|key| self.focus.get(key))
            .cloned()
    }

    pub(crate) fn cached_texture(&self, url: Option<&str>) -> Option<fluxa_ui::gfx::TextureId> {
        let url = fluxa_artwork::normalize_url(url?)?;
        self.latest_keys
            .get(&url)
            .and_then(|key| self.textures.get(key))
            .map(ArtworkTexture::id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Delay, Frame, Rgba, RgbaImage};

    fn write_gif(path: &std::path::Path) {
        let frames = [255u8, 0, 128].map(|red| {
            Frame::from_parts(
                RgbaImage::from_pixel(16, 16, Rgba([red, 0, 0, 255])),
                0,
                0,
                Delay::from_numer_denom_ms(40, 1),
            )
        });
        let mut bytes = Vec::new();
        image::codecs::gif::GifEncoder::new(&mut bytes)
            .encode_frames(frames)
            .unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    fn reel_frame(shade: u8, restarted: bool) -> super::AnimationFrame {
        super::AnimationFrame {
            image: std::sync::Arc::new(super::color_image([1, 1], vec![shade, 0, 0, 255])),
            duration: std::time::Duration::from_millis(40),
            restarted,
        }
    }

    #[test]
    fn recorded_loop_carries_on_where_the_decoder_stopped() {
        let mut reel = super::Reel::default();
        for shade in [1, 2, 3] {
            reel.keep(&reel_frame(shade, false), 1024);
        }
        assert!(reel.play().is_none());
        reel.keep(&reel_frame(1, true), 1024);
        let shown = (0..5)
            .map(|_| reel.play().unwrap().image.pixels[0][0])
            .collect::<Vec<_>>();
        assert_eq!(shown, [2, 3, 1, 2, 3]);
        assert_eq!(reel.bytes, 12);
    }

    #[test]
    fn large_devices_do_not_keep_gigabytes_of_artwork() {
        let sixteen_gb = Some(16 * 1024 * 1024);
        assert_eq!(texture_byte_budget(sixteen_gb), MAX_ARTWORK_TEXTURE_BYTES);
        assert!(texture_byte_budget(Some(2 * 1024 * 1024)) < MAX_ARTWORK_TEXTURE_BYTES);
    }

    #[test]
    fn loop_over_the_budget_keeps_streaming() {
        let mut reel = super::Reel::default();
        reel.keep(&reel_frame(1, false), 4);
        reel.keep(&reel_frame(2, false), 0);
        reel.keep(&reel_frame(1, true), 1024);
        assert!(!reel.complete());
        assert_eq!(reel.bytes, 0);
    }

    #[test]
    fn animated_background_streams_into_one_texture() {
        let directory = std::env::temp_dir().join(format!("fluxa-media-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("loop.gif");
        write_gif(&path);
        let url = path.to_string_lossy().into_owned();

        let context = fluxa_ui::gfx::Context::default();
        let mut loader = ArtworkLoader::new(None);
        let started = Instant::now();
        let mut first = None;
        let mut last = None;
        let mut advanced = 0;
        while started.elapsed() < Duration::from_secs(5) && advanced < 4 {
            loader.poll(&context, || {});
            loader.begin_frame();
            if let Some(media) =
                loader.media_texture_for_priority(Some(&url), [64, 64], ArtworkFetchPriority::Hero)
            {
                assert_eq!(media.image_size, [16, 16]);
                first.get_or_insert(media.texture);
                assert_eq!(first, Some(media.texture));
                let next = loader.next_animation_frame();
                if next.is_some() && next != last {
                    advanced += 1;
                }
                last = next;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = std::fs::remove_dir_all(&directory);
        assert!(advanced >= 4, "animation never advanced");
    }

    #[test]
    fn static_image_falls_back_to_a_plain_texture() {
        let directory = std::env::temp_dir().join(format!("fluxa-still-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("still.png");
        RgbaImage::from_pixel(16, 16, Rgba([9, 9, 9, 255]))
            .save(&path)
            .unwrap();
        let url = path.to_string_lossy().into_owned();

        let context = fluxa_ui::gfx::Context::default();
        let mut loader = ArtworkLoader::new(None);
        let started = Instant::now();
        let mut media = None;
        while started.elapsed() < Duration::from_secs(5) && media.is_none() {
            loader.poll(&context, || {});
            loader.begin_frame();
            media =
                loader.media_texture_for_priority(Some(&url), [64, 64], ArtworkFetchPriority::Hero);
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = std::fs::remove_dir_all(&directory);
        assert!(media.is_some());
        assert!(loader.next_animation_frame().is_none());
    }

    #[test]
    fn video_background_plays_through_mpv() {
        let directory = std::env::temp_dir().join(format!("fluxa-video-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("clip.mp4");
        let made = std::process::Command::new("ffmpeg")
            .args([
                "-v",
                "quiet",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc=size=160x90:rate=24",
            ])
            .args(["-t", "2", "-pix_fmt", "yuv420p"])
            .arg(&path)
            .status();
        if !made.is_ok_and(|status| status.success()) {
            let _ = std::fs::remove_dir_all(&directory);
            return;
        }
        let url = path.to_string_lossy().into_owned();

        let context = fluxa_ui::gfx::Context::default();
        let mut loader = ArtworkLoader::new(None);
        let started = Instant::now();
        let mut sized = None;
        let mut advanced = 0;
        let mut last = None;
        while started.elapsed() < Duration::from_secs(20) && advanced < 6 {
            loader.poll(&context, || {});
            loader.begin_frame();
            if let Some(media) =
                loader.media_texture_for_priority(Some(&url), [64, 64], ArtworkFetchPriority::Hero)
            {
                if media.image_size[0] > 1 {
                    sized = Some(media.image_size);
                    let next = loader.next_animation_frame();
                    if next != last {
                        advanced += 1;
                    }
                    last = next;
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = std::fs::remove_dir_all(&directory);
        assert_eq!(sized, Some([64, 36]));
        assert!(advanced >= 6, "video never advanced");
    }
}
