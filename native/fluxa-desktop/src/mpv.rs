use std::ffi::{CStr, c_void};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU64, Ordering},
    mpsc::{self, Receiver, TryRecvError},
};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use ash::vk::Handle as _;
use fluxa_host::{
    DeviceOpener, PlaybackStats, Thumbnail, ThumbnailPlan, ThumbnailProgress, VideoBackend,
    VideoCommand, VideoStatus,
};

use crate::mpv_common::MpvSession;

const FRAME_SIZE: [u32; 2] = [1920, 1080];

fn frame_size(aspect: f32) -> [u32; 2] {
    if aspect <= 0.0 {
        return FRAME_SIZE;
    }
    let area = (FRAME_SIZE[0] * FRAME_SIZE[1]) as f32;
    [(area * aspect).sqrt(), (area / aspect).sqrt()].map(|side| (side.round() as u32 + 1) & !1)
}

pub type Wake = Arc<dyn Fn() + Send + Sync>;

pub struct MpvBackend {
    wake: Wake,
    pending: Option<Receiver<Result<MpvPlayer, String>>>,
    openers: Vec<JoinHandle<()>>,
    resume: Option<f64>,
    player: Option<MpvPlayer>,
    error: Option<String>,
    url: Option<String>,
    plan: ThumbnailPlan,
    audio: Vec<(String, String)>,
    shaders: String,
    motion: String,
    size: [u32; 2],
    preview: bool,
    queued: Vec<VideoCommand>,
}

impl MpvBackend {
    pub fn new(wake: Wake) -> Self {
        Self {
            wake,
            pending: None,
            openers: Vec::new(),
            resume: None,
            player: None,
            error: None,
            url: None,
            plan: ThumbnailPlan::default(),
            audio: Vec::new(),
            shaders: String::new(),
            motion: String::new(),
            size: FRAME_SIZE,
            preview: false,
            queued: Vec::new(),
        }
    }

    fn start(
        &mut self,
        instance: &wgpu::Instance,
        device: &wgpu::Device,
        url: &str,
        preview: bool,
    ) {
        let resume = self.resume.take().filter(|_| !preview);
        self.stop();
        let (sender, receiver) = mpsc::channel();
        let instance = instance.clone();
        let device = device.clone();
        let url = url.to_owned();
        let target = url.clone();
        let plan = self.plan.clone();
        let audio = self.audio.clone();
        let wake = self.wake.clone();
        self.openers.retain(|opener| !opener.is_finished());
        self.openers.push(std::thread::spawn(move || {
            let player = MpvPlayer::new(
                &instance,
                &device,
                &target,
                resume,
                preview,
                &plan,
                &audio,
                wake.clone(),
            );
            let _ = sender.send(player);
            wake();
        }));
        self.url = Some(url.clone());
        self.pending = Some(receiver);
        self.preview = preview;
    }
}

impl Drop for MpvBackend {
    fn drop(&mut self) {
        self.stop();
        for opener in self.openers.drain(..) {
            let _ = opener.join();
        }
    }
}

fn device_audio() -> serde_json::Value {
    if cfg!(target_os = "windows") {
        serde_json::json!({"passthrough": ["truehd", "dts-hd", "eac3", "ac3", "dts"]})
    } else {
        serde_json::json!({})
    }
}

impl VideoBackend for MpvBackend {
    fn configure(&mut self, settings: &serde_json::Value) {
        if let Some(plan) = fluxa_host::video_plan(settings, &device_audio()) {
            self.audio = fluxa_host::mpv_options(&plan);
        }
    }

    fn device_opener(&self) -> Option<DeviceOpener> {
        Some(Arc::new(open_shared_device))
    }

    fn load(&mut self, instance: &wgpu::Instance, device: &wgpu::Device, url: &str) {
        self.start(instance, device, url, false);
    }

    fn starts_at(&self) -> bool {
        true
    }

    fn start_at(&mut self, seconds: f64) -> bool {
        self.resume = Some(seconds);
        true
    }

    fn load_preview(&mut self, instance: &wgpu::Instance, device: &wgpu::Device, url: &str) {
        self.start(instance, device, url, true);
    }

    fn media_session(&mut self, plan: &serde_json::Value) {
        #[cfg(target_os = "linux")]
        crate::mpris::publish(plan);
        #[cfg(target_os = "windows")]
        crate::smtc::publish(plan);
    }

    fn stop(&mut self) {
        #[cfg(target_os = "linux")]
        crate::mpris::clear();
        #[cfg(target_os = "windows")]
        crate::smtc::clear();
        if let Some(mut player) = self.player.take() {
            player.session.stop();
        }
        self.pending = None;
        self.queued.clear();
        self.error = None;
        self.url = None;
    }

    fn display_aspect(&mut self, aspect: f32) {
        self.size = frame_size(aspect);
        if !self.preview
            && let Some(player) = self.player.as_ref()
        {
            player.frames.resize(self.size);
        }
    }

    fn command(&mut self, command: VideoCommand) {
        if let VideoCommand::Shaders(shaders) = command {
            self.shaders = shaders;
            if let Some(player) = self.player.as_ref().filter(|_| !self.preview) {
                apply_shaders(player, &self.shaders);
            }
            return;
        }
        if let VideoCommand::Motion(motion) = command {
            self.motion = motion;
            if let Some(player) = self.player.as_ref().filter(|_| !self.preview) {
                apply_motion(player, &self.motion);
            }
            return;
        }
        let Some(player) = self.player.as_mut() else {
            if self.pending.is_some() {
                self.queued.push(command);
            }
            return;
        };
        let result = player.session.command(command);
        if let Err(error) = result {
            eprintln!("[fluxa-desktop] mpv command failed: {error}");
        }
    }

    fn frame_driven(&self) -> bool {
        true
    }

    fn track_count(&mut self) -> usize {
        self.player
            .as_ref()
            .map_or(0, |player| player.session.track_count())
    }

    fn render(&mut self, device: &wgpu::Device) -> Option<wgpu::TextureView> {
        if let Some(receiver) = self.pending.as_ref() {
            match receiver.try_recv() {
                Ok(Ok(player)) => {
                    self.pending = None;
                    if !self.preview && !self.shaders.is_empty() {
                        apply_shaders(&player, &self.shaders);
                    }
                    if !self.preview {
                        apply_motion(&player, &self.motion);
                    }
                    if !self.preview {
                        player.frames.resize(self.size);
                    }
                    self.player = Some(player);
                    for command in std::mem::take(&mut self.queued) {
                        self.command(command);
                    }
                }
                Ok(Err(error)) => {
                    eprintln!("[fluxa-desktop] mpv setup failed: {error}");
                    self.pending = None;
                    self.error = Some(error);
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    self.pending = None;
                    self.error = Some("mpv setup worker stopped".to_owned());
                }
            }
        }
        let player = self.player.as_mut()?;
        match player.render(device) {
            Ok(view) => view,
            Err(error) => {
                eprintln!("[fluxa-desktop] mpv frame failed: {error}");
                self.player = None;
                self.error = Some(error);
                None
            }
        }
    }

    fn analyze_audio(
        &mut self,
        url: &str,
        start: f64,
        length: f64,
    ) -> Option<std::sync::mpsc::Receiver<Option<fluxa_host::SpeechEnergy>>> {
        Some(crate::mpv_common::analyze_audio(url, start, length))
    }

    fn analyze_voice(
        &mut self,
        url: &str,
        start: f64,
        length: f64,
    ) -> Option<std::sync::mpsc::Receiver<Option<fluxa_host::VoiceActivity>>> {
        Some(crate::mpv_common::analyze_voice(url, start, length))
    }

    fn extract_subtitle(
        &mut self,
        url: &str,
        track: &str,
        start: f64,
        length: f64,
    ) -> Option<std::sync::mpsc::Receiver<Option<fluxa_host::ExtractedSubtitle>>> {
        Some(crate::mpv_common::extract_subtitle(
            url, track, start, length,
        ))
    }

    fn tracks(&mut self) -> Vec<fluxa_host::VideoTrack> {
        self.player
            .as_ref()
            .map(|player| player.session.tracks())
            .unwrap_or_default()
    }

    fn status(&mut self) -> VideoStatus {
        let Some(player) = self.player.as_mut() else {
            return VideoStatus {
                error: self.error.clone(),
                volume: 100.0,
                ..VideoStatus::default()
            };
        };
        let has_frame = player.first_frame;
        player.session.status(has_frame, self.error.clone())
    }

    fn tracks_version(&self) -> u64 {
        self.player
            .as_ref()
            .map_or(0, |player| player.session.tracks_version())
    }

    fn stats(&mut self) -> Option<PlaybackStats> {
        Some(self.player.as_mut()?.session.stats())
    }

    fn dialogue(&mut self) -> Vec<String> {
        self.player
            .as_ref()
            .map(|player| player.session.dialogue())
            .unwrap_or_default()
    }

    fn thumbnails(&mut self, plan: &ThumbnailPlan) {
        self.plan = plan.clone();
        if let Some(player) = self.player.as_mut() {
            player.session.set_thumbnails(plan);
        }
    }

    fn thumbnail_progress(&mut self) -> Option<ThumbnailProgress> {
        self.player.as_ref()?.session.thumbnail_progress()
    }

    fn release_start(&mut self) {
        if let Some(player) = self.player.as_mut() {
            player.session.release_start();
        }
    }

    fn request_thumbnail(&mut self, time: f64) {
        if let Some(player) = self.player.as_mut() {
            player.session.request_thumbnail(time);
        }
    }

    fn take_thumbnail(&mut self) -> Option<Thumbnail> {
        self.player.as_mut()?.session.take_thumbnail()
    }
}

fn apply_motion(player: &MpvPlayer, profile: &str) {
    let profile = if profile.is_empty() {
        "motion-off"
    } else {
        profile
    };
    if let Err(error) = player
        .session
        .client()
        .command_args(&["apply-profile", profile])
    {
        eprintln!("[fluxa-desktop] mpv motion profile failed: {error}");
    }
}

fn apply_shaders(player: &MpvPlayer, profile: &str) {
    let commands: Vec<Vec<String>> = if !profile.is_empty() {
        let mut commands = vec![vec![
            "change-list".into(),
            "glsl-shaders".into(),
            "clr".into(),
            String::new(),
        ]];
        commands.push(vec!["apply-profile".into(), profile.into()]);
        commands.extend([
            vec!["set".into(), "scale".into(), "ewa_lanczossharp".into()],
            vec!["set".into(), "cscale".into(), "ewa_lanczos".into()],
            vec!["set".into(), "dscale".into(), "mitchell".into()],
            vec!["set".into(), "correct-downscaling".into(), "yes".into()],
            vec!["set".into(), "linear-downscaling".into(), "yes".into()],
        ]);
        commands
    } else {
        vec![
            vec![
                "change-list".into(),
                "glsl-shaders".into(),
                "clr".into(),
                String::new(),
            ],
            vec!["set".into(), "scale".into(), "bilinear".into()],
            vec!["set".into(), "cscale".into(), "bilinear".into()],
        ]
    };
    for command in commands {
        let args = command.iter().map(String::as_str).collect::<Vec<_>>();
        if let Err(error) = player.session.client().command_args(&args) {
            eprintln!("[fluxa-desktop] mpv shader command failed: {error}");
        }
    }
}

const FRAME_BUFFERS: usize = 3;

fn hdr_target_options() -> Vec<(String, String)> {
    let mut options = vec![
        ("target-trc".to_owned(), "pq".to_owned()),
        ("target-prim".to_owned(), "bt.2020".to_owned()),
    ];
    if let Some(peak) = fluxa_host::hdr::peak_nits() {
        options.push(("target-peak".to_owned(), format!("{}", peak.round() as u32)));
    }
    options
}

struct MpvPlayer {
    session: MpvSession,
    frames: Arc<FrameSlot>,
    thread: Option<std::thread::JoinHandle<()>>,
    first_frame: bool,
    bars: Option<Letterbox>,
    /// Set when frames come from the D3D11 path and must be fenced into DX12.
    #[cfg(target_os = "windows")]
    host: Option<crate::mpv_d3d11::Host>,
}

const LETTERBOX_SETTLE: Duration = Duration::from_secs(1);
const LETTERBOX_OPENING: Duration = Duration::from_millis(300);
const LETTERBOX_PATIENCE: Duration = Duration::from_secs(3);

#[derive(Default)]
struct Letterbox {
    applied: i64,
    pending: Option<(i64, Instant)>,
    measured: bool,
    first_frame: Option<Instant>,
}

impl Letterbox {
    fn observe(&mut self, height: i64, top: i64, visible: i64, now: Instant) -> Option<i64> {
        let bottom = height - top - visible;
        if visible * 10 < height * 6 || (top - bottom).abs() > 8 {
            self.pending = None;
            return None;
        }
        let bar = top.min(bottom).max(0);
        let since = match self.pending {
            Some((waiting, since)) if waiting == bar => since,
            _ => {
                self.pending = Some((bar, now));
                now
            }
        };
        if bar >= self.applied {
            let hold = if self.measured {
                LETTERBOX_SETTLE
            } else {
                LETTERBOX_OPENING
            };
            if now.duration_since(since) < hold {
                return None;
            }
            self.measured = true;
        }
        if bar == self.applied {
            return None;
        }
        self.applied = bar;
        Some(bar)
    }

    fn reveals(&mut self, now: Instant) -> bool {
        let first = *self.first_frame.get_or_insert(now);
        self.measured || now.duration_since(first) >= LETTERBOX_PATIENCE
    }
}

#[derive(Default)]
struct FrameSlot {
    stop: AtomicBool,
    size: AtomicU64,
    latest: Mutex<Delivery>,
}

impl FrameSlot {
    fn resize(&self, [width, height]: [u32; 2]) {
        let packed = u64::from(width) << 32 | u64::from(height);
        self.size.store(packed, Ordering::Release);
    }

    fn resized(&self, current: [u32; 2]) -> Option<[u32; 2]> {
        let packed = self.size.load(Ordering::Acquire);
        let wanted = [(packed >> 32) as u32, packed as u32];
        (packed != 0 && wanted != current).then_some(wanted)
    }
}

#[derive(Default)]
struct Delivery {
    view: Option<wgpu::TextureView>,
    error: Option<String>,
    /// Frame number on the D3D11 path, 0 on the Vulkan path.
    serial: u64,
}

struct Target {
    view: wgpu::TextureView,
    image: u64,
    layout: i32,
}

unsafe extern "C" fn lock_queue(_ctx: *mut c_void, _family: u32, _index: u32) {
    fluxa_renderer::queue_gate::lock();
}

unsafe extern "C" fn unlock_queue(_ctx: *mut c_void, _family: u32, _index: u32) {
    fluxa_renderer::queue_gate::unlock();
}

impl MpvPlayer {
    fn new(
        instance: &wgpu::Instance,
        device: &wgpu::Device,
        url: &str,
        resume: Option<f64>,
        preview: bool,
        plan: &ThumbnailPlan,
        audio: &[(String, String)],
        wake: Wake,
    ) -> Result<Self, String> {
        let local =
            preview || url.starts_with("http://127.0.0.1:") || url.starts_with("http://localhost:");
        let hdr = !preview && fluxa_host::hdr::active();
        let (mut client, mut render) = if local {
            fluxa_mpv::MpvClientHandle::new_without_ytdl()?
        } else {
            fluxa_mpv::MpvClientHandle::new()?
        };
        #[cfg(target_os = "windows")]
        if crate::mpv_d3d11::is_dx12(device) {
            return Self::new_d3d11(
                device, client, render, url, resume, preview, plan, audio, wake, hdr,
            );
        }
        let handles = vulkan_handles(instance, device)?;
        if let Err(error) = render.create_vulkan_context(
            handles.instance,
            handles.phys_device,
            handles.device,
            handles.queue_index,
            1,
            handles.get_proc_address,
            &handles.extensions,
            Some(fluxa_mpv::VulkanQueueLock {
                lock: lock_queue,
                unlock: unlock_queue,
            }),
        ) {
            let _ = client.poll_events();
            for line in client.recent_log_lines() {
                eprintln!("[fluxa-desktop] mpv: {line}");
            }
            return Err(error);
        }
        let targets = (0..FRAME_BUFFERS)
            .map(|_| Target::new(device, FRAME_SIZE, hdr))
            .collect::<Result<Vec<_>, _>>()?;
        let sync = VulkanSync::new(device)?;
        let session = Self::begin(client, url, resume, preview, plan, audio, hdr)?;
        let frames = Arc::new(FrameSlot::default());
        let thread = {
            let frames = frames.clone();
            std::thread::Builder::new()
                .name("fluxa-mpv-render".to_owned())
                .spawn({
                    let device = device.clone();
                    move || render_loop(render, device, targets, sync, frames, wake, hdr)
                })
                .map_err(|error| format!("spawn mpv render thread: {error}"))?
        };
        Ok(Self {
            session,
            frames,
            thread: Some(thread),
            first_frame: false,
            bars: preview.then(Letterbox::default),
            #[cfg(target_os = "windows")]
            host: None,
        })
    }

    /// Options and the first `loadfile`, shared by every render path.
    fn begin(
        mut client: fluxa_mpv::MpvClientHandle,
        url: &str,
        resume: Option<f64>,
        preview: bool,
        plan: &ThumbnailPlan,
        audio: &[(String, String)],
        hdr: bool,
    ) -> Result<MpvSession, String> {
        client.apply_options(audio)?;
        if hdr {
            client.apply_options(&hdr_target_options())?;
        }
        if preview {
            client.apply_options(&[
                ("mute".to_owned(), "yes".to_owned()),
                ("loop-file".to_owned(), "inf".to_owned()),
                ("panscan".to_owned(), "1.0".to_owned()),
                ("hwdec".to_owned(), "auto-copy-safe".to_owned()),
                (
                    "vf".to_owned(),
                    "@bars:lavfi=[cropdetect=limit=24:round=2:reset=24]".to_owned(),
                ),
            ])?;
        }
        MpvSession::open(client, url, resume, preview, plan)
    }

    /// DX12 host: mpv draws on its own D3D11 device and `hwdec=d3d11va` stays
    /// on the GPU. See `mpv_d3d11` for how frames cross between the two.
    #[cfg(target_os = "windows")]
    fn new_d3d11(
        device: &wgpu::Device,
        mut client: fluxa_mpv::MpvClientHandle,
        mut render: fluxa_mpv::MpvRenderState,
        url: &str,
        resume: Option<f64>,
        preview: bool,
        plan: &ThumbnailPlan,
        audio: &[(String, String)],
        wake: Wake,
        hdr: bool,
    ) -> Result<Self, String> {
        let crate::mpv_d3d11::Created {
            bridge,
            host,
            views,
        } = crate::mpv_d3d11::Bridge::create(device, FRAME_BUFFERS, FRAME_SIZE, hdr)?;
        if let Err(error) = render.create_d3d11_context(bridge.device_ptr()) {
            let _ = client.poll_events();
            for line in client.recent_log_lines() {
                eprintln!("[fluxa-desktop] mpv: {line}");
            }
            return Err(error);
        }
        let session = Self::begin(client, url, resume, preview, plan, audio, hdr)?;
        let frames = Arc::new(FrameSlot::default());
        let thread = {
            let frames = frames.clone();
            std::thread::Builder::new()
                .name("fluxa-mpv-render".to_owned())
                .spawn({
                    let device = device.clone();
                    move || render_loop_d3d11(render, bridge, device, views, frames, wake, hdr)
                })
                .map_err(|error| format!("spawn mpv render thread: {error}"))?
        };
        Ok(Self {
            session,
            frames,
            thread: Some(thread),
            first_frame: false,
            bars: preview.then(Letterbox::default),
            host: Some(host),
        })
    }

    fn render(&mut self, device: &wgpu::Device) -> Result<Option<wgpu::TextureView>, String> {
        if self.session.events()?
            && let Some(bars) = self.bars.as_mut()
        {
            *bars = Letterbox::default();
            let _ = self.session.client().command(&["set", "video-zoom", "0"]);
        }
        if let Some(bars) = self.bars.as_mut() {
            let number = |name: &str| {
                self.session
                    .client()
                    .get_string_property(name)
                    .and_then(|value| value.parse::<i64>().ok())
            };
            let detected = number("video-params/h")
                .zip(number("vf-metadata/bars/lavfi.cropdetect.y"))
                .zip(number("vf-metadata/bars/lavfi.cropdetect.h"));
            if let Some(((height, top), visible)) = detected
                && let Some(bar) = bars.observe(height, top, visible, Instant::now())
            {
                let zoom = (height as f64 / (height - 2 * bar) as f64).log2();
                let _ = self
                    .session
                    .client()
                    .command(&["set", "video-zoom", &zoom.to_string()]);
            }
        }
        let mut latest = self.frames.latest.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(error) = latest.error.take() {
            return Err(error);
        }
        let view = latest.view.take();
        let serial = std::mem::take(&mut latest.serial);
        drop(latest);
        #[cfg(target_os = "windows")]
        if let (Some(host), true) = (self.host.as_ref(), view.is_some() && serial > 0) {
            host.take(device, serial)?;
        }
        #[cfg(not(target_os = "windows"))]
        let _ = (device, serial);
        let view = view.filter(|_| {
            self.bars
                .as_mut()
                .is_none_or(|bars| bars.reveals(Instant::now()))
        });
        self.first_frame |= view.is_some();
        Ok(view)
    }
}

impl Drop for MpvPlayer {
    fn drop(&mut self) {
        self.frames.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Target {
    fn new(device: &wgpu::Device, size: [u32; 2], hdr: bool) -> Result<Self, String> {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("fluxa-mpv-frame"),
            size: wgpu::Extent3d {
                width: size[0],
                height: size[1],
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: if hdr {
                wgpu::TextureFormat::Rgb10a2Unorm
            } else {
                wgpu::TextureFormat::Bgra8Unorm
            },
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let image = {
            let hal_texture = unsafe { texture.as_hal::<wgpu::hal::api::Vulkan>() }
                .ok_or_else(|| "wgpu Vulkan texture handle unavailable".to_owned())?;
            unsafe { hal_texture.raw_handle() }.as_raw()
        };
        Ok(Self {
            view,
            image,
            layout: 0,
        })
    }
}

fn render_loop(
    mut render: fluxa_mpv::MpvRenderState,
    device: wgpu::Device,
    mut targets: Vec<Target>,
    mut sync: VulkanSync,
    frames: Arc<FrameSlot>,
    wake: Wake,
    hdr: bool,
) {
    let mut next = 0;
    let mut size = FRAME_SIZE;
    while !frames.stop.load(Ordering::Acquire) {
        let resized = frames.resized(size);
        if let Some(wanted) = resized {
            let fresh = (0..targets.len())
                .map(|_| Target::new(&device, wanted, hdr))
                .collect::<Result<Vec<_>, _>>();
            match fresh {
                Ok(fresh) => {
                    sync.wait_idle();
                    targets = fresh;
                    next = 0;
                    size = wanted;
                }
                Err(error) => {
                    frames
                        .latest
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .error = Some(error);
                    wake();
                    break;
                }
            }
        }
        if !render.vulkan_frame_ready() && resized.is_none() {
            std::thread::sleep(Duration::from_millis(1));
            continue;
        }
        let target = &mut targets[next];
        let (wait, signal) = sync.next_pair();
        let mut image = fluxa_mpv::VulkanTargetImage {
            image: target.image,
            // VK_FORMAT_A2B10G10R10_UNORM_PACK32 for HDR, VK_FORMAT_B8G8R8A8_UNORM otherwise
            format: if hdr { 64 } else { 44 },
            w: size[0] as i32,
            h: size[1] as i32,
            usage: (ash::vk::ImageUsageFlags::COLOR_ATTACHMENT
                | ash::vk::ImageUsageFlags::SAMPLED
                | ash::vk::ImageUsageFlags::TRANSFER_DST)
                .as_raw(),
            layout: target.layout,
            wait_semaphore: wait.as_raw(),
            signal_semaphore: signal.as_raw(),
        };
        let result = render.render_vulkan_frame(&mut image);
        target.layout = image.layout;
        let mut latest = frames.latest.lock().unwrap_or_else(|e| e.into_inner());
        match result {
            Ok(()) => {
                render.report_swap();
                latest.view = Some(target.view.clone());
                next = (next + 1) % targets.len();
            }
            Err(error) => {
                latest.error = Some(error);
                drop(latest);
                wake();
                break;
            }
        }
        drop(latest);
        wake();
    }
    drop(render);
    sync.wait_idle();
    drop(targets);
}

#[cfg(target_os = "windows")]
fn render_loop_d3d11(
    mut render: fluxa_mpv::MpvRenderState,
    mut bridge: crate::mpv_d3d11::Bridge,
    device: wgpu::Device,
    mut views: Vec<wgpu::TextureView>,
    frames: Arc<FrameSlot>,
    wake: Wake,
    hdr: bool,
) {
    let mut serial = 0u64;
    let mut size = FRAME_SIZE;
    while !frames.stop.load(Ordering::Acquire) {
        let resized = frames.resized(size);
        if let Some(wanted) = resized {
            match bridge.resize(&device, wanted, hdr) {
                Ok(fresh) => {
                    views = fresh;
                    size = wanted;
                }
                Err(error) => {
                    frames
                        .latest
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .error = Some(error);
                    wake();
                    break;
                }
            }
        }
        if !render.vulkan_frame_ready() && resized.is_none() {
            std::thread::sleep(Duration::from_millis(1));
            continue;
        }
        let next = serial + 1;
        let result = bridge
            .before_draw(next)
            .and_then(|()| {
                render.render_d3d11_frame(
                    bridge.texture_ptr(next),
                    crate::mpv_d3d11::dxgi_format(hdr),
                    size[0] as i32,
                    size[1] as i32,
                )
            })
            .and_then(|()| bridge.after_draw(next));
        let mut latest = frames.latest.lock().unwrap_or_else(|e| e.into_inner());
        match result {
            Ok(()) => {
                serial = next;
                render.report_swap();
                latest.view = Some(views[bridge.view_index(next)].clone());
                latest.serial = next;
            }
            Err(error) => {
                latest.error = Some(error);
                drop(latest);
                wake();
                break;
            }
        }
        drop(latest);
        wake();
    }
    drop(render);
    drop(views);
    drop(bridge);
}

struct VulkanSync {
    device: ash::Device,
    semaphores: [ash::vk::Semaphore; 2],
    previous: Option<ash::vk::Semaphore>,
    next: usize,
}

impl VulkanSync {
    fn new(device: &wgpu::Device) -> Result<Self, String> {
        let hal_device = unsafe { device.as_hal::<wgpu::hal::api::Vulkan>() }
            .ok_or_else(|| "wgpu Vulkan device handle unavailable".to_owned())?;
        let device = hal_device.raw_device().clone();
        let info = ash::vk::SemaphoreCreateInfo::default();
        let first = unsafe { device.create_semaphore(&info, None) }
            .map_err(|error| format!("create mpv semaphore: {error:?}"))?;
        let second = match unsafe { device.create_semaphore(&info, None) } {
            Ok(semaphore) => semaphore,
            Err(error) => {
                unsafe { device.destroy_semaphore(first, None) };
                return Err(format!("create mpv semaphore: {error:?}"));
            }
        };
        Ok(Self {
            device,
            semaphores: [first, second],
            previous: None,
            next: 0,
        })
    }

    fn next_pair(&mut self) -> (ash::vk::Semaphore, ash::vk::Semaphore) {
        let signal = self.semaphores[self.next];
        self.next = (self.next + 1) % self.semaphores.len();
        let wait = self
            .previous
            .replace(signal)
            .unwrap_or(ash::vk::Semaphore::null());
        (wait, signal)
    }

    fn wait_idle(&self) {
        let _queue = fluxa_renderer::queue_gate::guard();
        let _ = unsafe { self.device.device_wait_idle() };
    }
}

impl Drop for VulkanSync {
    fn drop(&mut self) {
        self.wait_idle();
        for semaphore in self.semaphores {
            unsafe { self.device.destroy_semaphore(semaphore, None) };
        }
    }
}

struct VulkanHandles {
    instance: *mut c_void,
    phys_device: *mut c_void,
    device: *mut c_void,
    queue_index: u32,
    get_proc_address: *mut c_void,
    extensions: Vec<*const i8>,
}

fn vulkan_handles(
    instance: &wgpu::Instance,
    device: &wgpu::Device,
) -> Result<VulkanHandles, String> {
    let hal_instance = unsafe { instance.as_hal::<wgpu::hal::api::Vulkan>() }
        .ok_or_else(|| "wgpu is not using the Vulkan backend".to_owned())?;
    let hal_device = unsafe { device.as_hal::<wgpu::hal::api::Vulkan>() }
        .ok_or_else(|| "wgpu Vulkan device handle unavailable".to_owned())?;
    let shared = hal_instance.shared_instance();
    Ok(VulkanHandles {
        instance: shared.raw_instance().handle().as_raw() as *mut c_void,
        phys_device: hal_device.raw_physical_device().as_raw() as *mut c_void,
        device: hal_device.raw_device().handle().as_raw() as *mut c_void,
        queue_index: hal_device.queue_family_index(),
        get_proc_address: shared.entry().static_fn().get_instance_proc_addr as *mut c_void,
        extensions: hal_device
            .enabled_device_extensions()
            .iter()
            .map(|extension| extension.as_ptr())
            .collect(),
    })
}

fn open_shared_device(
    adapter: &wgpu::Adapter,
    descriptor: &wgpu::DeviceDescriptor<'_>,
) -> Result<(wgpu::Device, wgpu::Queue), String> {
    // Only Vulkan needs extra extensions for mpv; DX12 shares through D3D11.
    if adapter.get_info().backend != wgpu::Backend::Vulkan {
        return pollster::block_on(adapter.request_device(descriptor))
            .map_err(|error| format!("create wgpu device: {error}"));
    }
    let hal_adapter = unsafe { adapter.as_hal::<wgpu::hal::api::Vulkan>() }
        .ok_or_else(|| "wgpu adapter is not backed by Vulkan".to_owned())?;
    let required: &[&CStr] = if cfg!(target_os = "linux") {
        &[
            c"VK_KHR_external_memory_fd",
            c"VK_KHR_external_semaphore_fd",
        ]
    } else {
        &[]
    };
    let capabilities = hal_adapter.physical_device_capabilities();
    let missing = required
        .iter()
        .filter(|extension| !capabilities.supports_extension(extension))
        .map(|extension| extension.to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    if !missing.is_empty() {
        return Err(format!("missing Vulkan extensions: {}", missing.join(", ")));
    }
    let callback = Box::new(
        move |args: wgpu::hal::vulkan::CreateDeviceCallbackArgs<'_, '_, '_>| {
            for &extension in required {
                if !args.extensions.contains(&extension) {
                    args.extensions.push(extension);
                }
            }
        },
    );
    let hal_device = unsafe {
        hal_adapter.open_with_callback(
            descriptor.required_features,
            &descriptor.required_limits,
            &descriptor.memory_hints,
            Some(callback),
        )
    }
    .map_err(|error| format!("open Vulkan device: {error}"))?;
    unsafe { adapter.create_device_from_hal(hal_device, descriptor) }
        .map_err(|error| format!("create wgpu device: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bars_are_cut_after_holding_and_restored_at_once() {
        let mut bars = Letterbox::default();
        let start = Instant::now();
        assert_eq!(bars.observe(1080, 140, 800, start), None);
        assert_eq!(
            bars.observe(1080, 140, 800, start + LETTERBOX_SETTLE),
            Some(140)
        );
        assert_eq!(
            bars.observe(1080, 0, 1080, start + LETTERBOX_SETTLE),
            Some(0)
        );
    }

    #[test]
    fn picture_waits_for_the_measurement() {
        let mut bars = Letterbox::default();
        let start = Instant::now();
        assert!(!bars.reveals(start));
        bars.observe(1080, 140, 800, start);
        assert_eq!(
            bars.observe(1080, 140, 800, start + LETTERBOX_OPENING),
            Some(140)
        );
        assert!(bars.reveals(start + LETTERBOX_OPENING));
    }

    #[test]
    fn dark_or_lopsided_frames_are_not_bars() {
        let mut bars = Letterbox::default();
        let start = Instant::now();
        for at in [start, start + LETTERBOX_SETTLE] {
            assert_eq!(bars.observe(1080, 500, 80, at), None);
            assert_eq!(bars.observe(1080, 200, 870, at), None);
        }
    }
}
