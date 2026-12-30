use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Profile {
    Player,
    Thumbnail,
    Clip,
}

#[derive(Clone, Copy)]
struct NativeOutput<'a> {
    #[cfg_attr(not(any(target_os = "android", target_vendor = "apple")), allow(dead_code))]
    surface: Option<usize>,
    options: &'a [(&'a str, &'a str)],
}

const HANDHELD_OPTIONS: &[(&str, &str)] = &[
    ("keep-open", "yes"),
    ("cache-secs", "60"),
    ("demuxer-max-bytes", "96MiB"),
    ("demuxer-lavf-o", "allowed_extensions=ALL"),
    ("network-timeout", "15"),
    ("sub-auto", "fuzzy"),
    ("sub-ass", "yes"),
    ("sub-ass-override", "scale"),
    ("audio-display", "no"),
    ("thumbnail-width", "320"),
];

impl MpvClientHandle {
    fn new_internal(
        profile: Profile,
        scripts: &[PathBuf],
        native: Option<NativeOutput<'_>>,
        disable_ytdl: bool,
        overrides: &[(&str, &str)],
    ) -> Result<(Self, MpvRenderState), String> {
        let api = MpvApi::load()?;
        let handle = unsafe { (api.mpv_create)() };
        if handle.is_null() {
            return Err("mpv_create returned null".to_string());
        }
        let api = Arc::new(api);
        let frame_state = Arc::new(MpvFrameState::new());

        let client = Self {
            api: api.clone(),
            handle,
            frame_state: frame_state.clone(),
            log_ring: std::collections::VecDeque::new(),
            audio_refusals: 0,
            skip_end_error: false,
            pending_unpause: false,
            hold_unpause: false,
            replacing: Replacing::Started,
            current_url: None,
            static_properties: HashMap::new(),
            diagnostics: HashMap::new(),
            stats_asked: Mutex::new(None),
            lines_asked: None,
            tracks: Mutex::new(Vec::new()),
            tracks_version: AtomicU64::new(0),
            choices: AtomicU64::new(0),
            chapters: Vec::new(),
            chapters_changed: false,
            asked: Mutex::new(HashMap::new()),
            thumbnails: std::collections::VecDeque::new(),
            failed: None,
            audio_policy: Mutex::new(MpvAudioPolicyState::default()),
            next_async_command_id: AtomicU64::new(2000),
            native_surface: native.is_some(),
        };
        let render = MpvRenderState {
            api: api.clone(),
            handle,
            render_context: ptr::null_mut(),
            buffer: Vec::new(),
            width: 0,
            height: 0,
            frame_state,
        };

        if profile != Profile::Player {
            client.set_option("terminal", "no")?;
            client.set_option("config", "no")?;
            client.set_option("vo", "libmpv")?;
            client.set_option("ao", "null")?;
            client.set_option("audio", "no")?;
            client.set_option("idle", "yes")?;
            if let Err(error) = client.set_option("osc", "no") {
                log::warn!("set_option(osc, no) failed (mpv build without lua/OSC?): {error}");
            }
            client.set_option("osd-level", "0")?;
            if profile == Profile::Clip {
                client.set_option("pause", "no")?;
                client.set_option("hwdec", "no")?;
                client.set_option("loop-file", "inf")?;
                client.set_option("sid", "no")?;
                client.set_option("cache", "yes")?;
                client.set_option("cache-secs", "10")?;
                client.set_option("demuxer-max-bytes", "32MiB")?;
                client.set_option("demuxer-readahead-secs", "5")?;
                let _ = client.set_option("ytdl", "no");
            } else {
                // Thumbnail seeks favor responsiveness over exact frame accuracy.
                // These are the same low-cost defaults used by ThumbFast's helper.
                client.set_option("hr-seek", "no")?;
                client.set_option("pause", "yes")?;
                client.set_option("hwdec", "no")?;
                client.set_option("cache", "yes")?;
                client.set_option("cache-secs", "1")?;
                client.set_option("demuxer-max-bytes", "128KiB")?;
                client.set_option("demuxer-readahead-secs", "0")?;
                client.set_option("vd-lavc-skiploopfilter", "all")?;
                client.set_option("vd-lavc-fast", "yes")?;
                client.set_option("vd-lavc-threads", "2")?;
                client.set_option("sws-scaler", "fast-bilinear")?;
                client.set_option("vf", "scale=240:135")?;
            }
            client.set_option("screenshot-format", "jpg")?;
            client.set_option("screenshot-jpeg-quality", "65")?;
        } else {
            client.set_option("terminal", "no")?;
            match USER_CONFIG_DIR.get() {
                Some(dir) => {
                    client.set_option("config-dir", &dir.to_string_lossy())?;
                    client.set_option("config", "yes")?;
                }
                None => client.set_option("config", "no")?,
            }
            if disable_ytdl && let Err(error) = client.set_option("ytdl", "no") {
                log::warn!("set_option(ytdl, no) failed (mpv build without lua?): {error}");
            }
            if native.is_none() {
                client.set_option("vo", "libmpv")?;
            }
            client.set_option("idle", "yes")?;
            client.set_option("keep-open", "yes")?;
            if let Err(error) = client.set_option("osc", "no") {
                log::warn!("set_option(osc, no) failed (mpv build without lua/OSC?): {error}");
            }
            client.set_option("osd-level", "0")?;
            client.set_option("osd-bar", "no")?;
            client.set_option("input-default-bindings", "yes")?;

            // GPU decode — auto-safe tries every platform API (VAAPI/NVDEC/DXVA2/VideoToolbox)
            // and falls back to software decode silently if none is available.
            if cfg!(target_os = "macos") {
                client.set_option("hwdec", "videotoolbox")?;
            } else {
                let hwdec = if std::env::var_os("FLUXA_NATIVE_AUTOTEST_SOFTWARE_DECODE").is_some() {
                    "no"
                } else {
                    "auto-safe"
                };
                client.set_option("hwdec", hwdec)?;
            }
            client.set_option("hwdec-codecs", "all")?;

            client.set_option("video-sync", "audio")?;

            client.set_option("cache-pause-initial", "yes")?;

            // Network stream buffering (important for HLS/DASH/torrent)
            client.set_option("cache", "yes")?;
            client.set_option("cache-secs", "30")?;
            client.set_option("demuxer-max-bytes", "150MiB")?;
            client.set_option("demuxer-readahead-secs", "10")?;

            // Lower audio latency and proper app name for PulseAudio/PipeWire
            client.set_option("audio-buffer", "0.2")?;
            client.set_option("audio-client-name", "fluxa")?;

            for script in scripts {
                if let Err(error) = client.set_option("script", &script.to_string_lossy()) {
                    log::warn!(
                        "mpv custom script could not be loaded {:?}: {error}",
                        script
                    );
                }
            }
        }

        for (name, value) in overrides {
            client.set_option(name, value)?;
        }
        if let Some(native) = native {
            client.configure_native(native)?;
        }

        let init_result = unsafe { (client.api.mpv_initialize)(client.handle) };
        if init_result < 0 {
            let message = client.api.error_string(init_result);
            // `client` is dropped on return and owns this handle. Destroying it
            // here as well would call mpv_terminate_destroy twice.
            return Err(format!("mpv_initialize failed: {message}"));
        }

        if profile != Profile::Player {
            return Ok((client, render));
        }

        // FLUXA_MPV_LOG raises it for a test (the TV app sets "v" while the
        // Hi10P direct rendering switch is on, to show whether it is used).
        let level = std::env::var("FLUXA_MPV_LOG")
            .ok()
            .filter(|level| ["info", "v", "debug"].contains(&level.as_str()))
            .unwrap_or_else(|| "info".into());
        let level = CString::new(level).unwrap();
        let log_result =
            unsafe { (client.api.mpv_request_log_messages)(client.handle, level.as_ptr()) };
        if log_result < 0 {
            log::warn!(
                "mpv: failed to enable info logging: {}",
                client.api.error_string(log_result)
            );
        } else {
            log::info!("mpv: info logging enabled");
        }

        let pause_name = CString::new("pause").unwrap();
        let observe_result = unsafe {
            (client.api.mpv_observe_property)(
                client.handle,
                PAUSE_OBSERVE_ID,
                pause_name.as_ptr(),
                MPV_FORMAT_FLAG,
            )
        };
        if observe_result < 0 {
            log::warn!(
                "mpv: failed to observe pause property: {}",
                client.api.error_string(observe_result)
            );
        }

        for (index, name) in STATIC_OBSERVE_PROPERTIES.iter().enumerate() {
            let name = CString::new(*name).unwrap();
            let result = unsafe {
                (client.api.mpv_observe_property)(
                    client.handle,
                    STATIC_OBSERVE_BASE + index as u64,
                    name.as_ptr(),
                    MPV_FORMAT_STRING,
                )
            };
            if result < 0 {
                log::debug!(
                    "mpv: failed to observe static property {name:?}: {}",
                    client.api.error_string(result)
                );
            }
        }
        for (id, name) in [
            (TRACK_LIST_OBSERVE_ID, c"track-list"),
            (CHAPTER_LIST_OBSERVE_ID, c"chapter-list"),
        ] {
            let result = unsafe {
                (client.api.mpv_observe_property)(client.handle, id, name.as_ptr(), MPV_FORMAT_NODE)
            };
            if result < 0 {
                log::warn!(
                    "mpv: failed to observe {name:?}: {}",
                    client.api.error_string(result)
                );
            }
        }

        Ok((client, render))
    }

    pub fn new() -> Result<(Self, MpvRenderState), String> {
        Self::new_with_scripts(Vec::new())
    }

    pub fn new_without_ytdl() -> Result<(Self, MpvRenderState), String> {
        Self::new_internal(Profile::Player, &[], None, true, &[])
    }

    pub fn new_with_scripts(scripts: Vec<PathBuf>) -> Result<(Self, MpvRenderState), String> {
        Self::new_internal(Profile::Player, &scripts, None, false, &[])
    }

    #[cfg(any(target_os = "android", target_vendor = "apple"))]
    pub fn new_native(
        surface: Option<usize>,
        options: &[(&str, &str)],
    ) -> Result<(Self, MpvRenderState), String> {
        let native = NativeOutput { surface, options };
        Self::new_internal(Profile::Player, &[], Some(native), true, &[])
    }

    fn configure_native(&self, native: NativeOutput<'_>) -> Result<(), String> {
        if cfg!(target_os = "android") {
            self.set_option("vo", "mediacodec_embed")?;
            self.set_option("hwdec", "mediacodec")?;
            self.set_option("ao", "audiotrack")?;
        } else {
            self.set_option("vo", "apple_native")?;
            self.set_option("hwdec", "videotoolbox")?;
            let audio = if cfg!(target_os = "macos") {
                "avfoundation,coreaudio"
            } else {
                "audiounit"
            };
            self.set_option("ao", audio)?;
        }
        if let Some(surface) = native.surface {
            self.attach_surface(surface)?;
        }
        let handheld = cfg!(not(target_os = "macos"));
        for (name, value) in HANDHELD_OPTIONS.iter().filter(|_| handheld).chain(native.options) {
            if let Err(error) = self.set_option(name, value) {
                log::warn!("mpv preference skipped: {error}");
            }
        }
        Ok(())
    }

    pub fn attach_surface(&self, surface: usize) -> Result<(), String> {
        self.set_option("wid", &(surface as isize as i64).to_string())
    }

    pub fn detach_surface(&self) -> Result<(), String> {
        self.set_option("vo", "null")?;
        self.set_option("wid", "0")
    }

    pub fn new_embedded(options: &[(&str, &str)]) -> Result<(Self, MpvRenderState), String> {
        Self::new_internal(Profile::Player, &[], None, true, options)
    }

    pub fn new_thumbnail() -> Result<(Self, MpvRenderState), String> {
        let (client, mut render) = Self::new_internal(Profile::Thumbnail, &[], None, false, &[])?;
        render.create_software_context()?;
        Ok((client, render))
    }

    pub(super) fn new_clip() -> Result<(Self, MpvRenderState), String> {
        let (client, mut render) = Self::new_internal(Profile::Clip, &[], None, true, &[])?;
        render.create_software_context()?;
        Ok((client, render))
    }

    pub fn load(&mut self, url: &str, start_at: Option<f64>) -> Result<(), String> {
        self.frame_state.loaded.store(false, Ordering::Release);
        let is_new_item = self.current_url.as_deref() != Some(url);
        self.current_url = Some(url.to_string());
        // A PCM retry for the same item must keep its one-shot latch. A new
        // item gets a fresh opportunity to use the route's bitstream path.
        if is_new_item {
            self.audio_policy.lock().unwrap().fallback_attempted = false;
            self.audio_refusals = 0;
        }
        for name in POSITION_PROPERTIES {
            self.static_properties.remove(*name);
        }
        self.failed = None;
        self.log_ring.clear();
        self.frame_state.frames_rendered.store(0, Ordering::Relaxed);
        self.frame_state
            .first_frame_presented
            .store(false, Ordering::Release);
        self.pending_unpause = true;
        self.frame_state.forget_video();
        let start = start_at
            .filter(|seconds| *seconds > 0.0)
            .map_or_else(|| "none".to_owned(), |seconds| format!("{seconds:.3}"));
        // In its turn before the file: `set_option` waits for mpv, and could overtake.
        self.command_args(&["set", "start", &start])?;
        self.frame_state
            .frame_ready_to_restore_audio
            .store(false, Ordering::Release);
        #[cfg(target_os = "windows")]
        {
            let already_muted_until_first_frame = self
                .frame_state
                .muted_until_first_frame
                .load(Ordering::Acquire);
            let restore_mute = if already_muted_until_first_frame {
                self.frame_state.restore_mute_value.load(Ordering::Acquire)
            } else {
                self.get_string_property("mute").as_deref() == Some("yes")
            };
            self.frame_state
                .muted_until_first_frame
                .store(true, Ordering::Release);
            self.frame_state
                .restore_mute_value
                .store(restore_mute, Ordering::Release);
            self.command_string("set mute yes")?;
        }
        if let Some(provider) = REQUEST_HEADERS.get() {
            let _ = self.set_http_headers(&provider(url));
        }
        self.asked
            .lock()
            .unwrap()
            .retain(|_, asked| !matches!(asked, Asked::Load));
        self.send(&["loadfile", url, "replace"], Asked::Load)?;
        self.replacing = Replacing::Sent;
        self.command_args(&["set", "pause", "yes"])?;
        self.frame_state.loaded.store(true, Ordering::Release);
        Ok(())
    }

    #[cfg(target_os = "macos")]
    pub fn fallback_to_videotoolbox_copy(&mut self) -> Result<(), String> {
        let url = self
            .current_url
            .clone()
            .ok_or_else(|| "no active media for VideoToolbox fallback".to_string())?;
        let position = self
            .get_string_property("time-pos")
            .and_then(|value| value.parse::<f64>().ok())
            .filter(|value| value.is_finite() && *value > 0.0);
        self.set_option("hwdec", "videotoolbox-copy")?;
        self.load(&url, position)
    }

    pub fn load_thumbnail(&mut self, url: &str) -> Result<(), String> {
        self.frame_state.loaded.store(false, Ordering::Release);
        self.frame_state.forget_video();
        self.command(&["loadfile", url, "replace"])?;
        self.frame_state.loaded.store(true, Ordering::Release);
        Ok(())
    }

    pub fn video_visible(&self) -> bool {
        if self.frame_state.video_rolling.load(Ordering::Acquire) {
            return true;
        }
        if !self.frame_state.video_started.load(Ordering::Acquire)
            || self.observed("paused-for-cache").as_deref() == Some("yes")
        {
            return false;
        }
        let (has_video_track, track_list_ready) = self.track_list_status();
        let shown = if self.native_surface {
            self.observed("vo-configured").as_deref() == Some("yes")
        } else {
            self.frame_state.video_shown.load(Ordering::Acquire)
        };
        let visible = shown
            || (track_list_ready && !has_video_track);
        self.frame_state
            .video_rolling
            .store(visible, Ordering::Release);
        visible
    }

    pub fn first_frame_presented(&self) -> bool {
        self.frame_state
            .first_frame_presented
            .load(Ordering::Acquire)
    }

    pub fn seek_to(&self, time_pos: f64) -> Result<(), String> {
        self.command_string(&format!("seek {time_pos:.3} absolute+exact"))
    }

    /// Dispatch a command originating from the UI. Startup resume/unpause work
    /// must never run later and overwrite an explicit user action.
    pub fn user_command(&mut self, command: &str) -> Result<(), String> {
        let command = command.trim();
        if command == "cycle pause" || command.starts_with("set pause ") {
            self.pending_unpause = false;
        }
        if command.starts_with("seek ") || command.starts_with("set time-pos ") {}
        self.command_string(command)
    }

    pub fn add_subtitle(
        &self,
        url: &str,
        title: Option<&str>,
        language: Option<&str>,
    ) -> Result<(), String> {
        let title = title.unwrap_or("Subtitle");
        match language.filter(|value| !value.is_empty()) {
            Some(language) => self.command_args(&["sub-add", url, "auto", title, language]),
            None => self.command_args(&["sub-add", url, "auto", title]),
        }
    }

    pub fn title(&self) -> Option<String> {
        self.get_string_property("media-title")
    }
}

impl Drop for MpvClientHandle {
    fn drop(&mut self) {
        unsafe {
            if !self.handle.is_null() {
                blocking(|| (self.api.mpv_terminate_destroy)(self.handle));
            }
        }
    }
}

impl Drop for MpvRenderState {
    fn drop(&mut self) {
        unsafe {
            if !self.render_context.is_null() {
                (self.api.mpv_render_context_free)(self.render_context);
            }
        }
    }
}

impl MpvThumbnailRenderer {
    pub fn new() -> Result<Self, String> {
        let (client, render) = MpvClientHandle::new_thumbnail()?;
        Ok(Self { client, render })
    }

    pub fn load_thumbnail(&mut self, url: &str) -> Result<(), String> {
        self.client.load_thumbnail(url)
    }

    pub fn query_property(&self, name: &str) -> Option<String> {
        self.client.query_property(name)
    }

    pub fn pump_events(&mut self) {
        let _ = self.client.poll_events();
    }

    pub fn seek_to(&self, time_pos: f64) -> Result<(), String> {
        self.client.seek_to(time_pos)
    }

    pub fn seek_thumbnail_to(&self, time_pos: f64) -> Result<(), String> {
        self.client
            .command_string(&format!("seek {time_pos:.3} absolute"))
    }

    pub fn set_paused(&self, paused: bool) -> Result<(), String> {
        self.client.command_string(if paused {
            "set pause yes"
        } else {
            "set pause no"
        })
    }

    pub fn screenshot_to_file(&self, path: &str) -> Result<(), String> {
        let escaped = path.replace('\\', "\\\\").replace('"', "\\\"");
        self.client
            .command_string(&format!("screenshot-to-file \"{escaped}\" video"))
    }

    pub fn render_thumbnail(&mut self, width: i32, height: i32) -> Result<Vec<u8>, String> {
        self.render.render_thumbnail(width, height)
    }
}
