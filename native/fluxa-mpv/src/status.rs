use super::*;

fn audio_passthrough_failure_text(details: &[String], message: &str) -> bool {
    let text = details
        .iter()
        .map(|line| line.to_ascii_lowercase())
        .chain(std::iter::once(message.to_ascii_lowercase()))
        .collect::<Vec<_>>();
    let output_mentioned = |line: &str| {
        line.contains("audio output")
            || line.contains("audio driver")
            || line.contains("audiotrack")
            || line.contains("spdif")
            || line.starts_with("ao:")
            || line.starts_with("ao/")
    };
    let failure_mentioned = |line: &str| {
        line.contains("failed")
            || line.contains("error")
            || line.contains("could not")
            || line.contains("cannot")
            || line.contains("unsupported")
            || line.contains("not supported")
            || line.contains("unavailable")
            || line.contains("refused")
    };
    text.iter()
        .any(|line| output_mentioned(line) && failure_mentioned(line))
}

/// Some Matroska files give the length of a picture in whole milliseconds: 42 ms is
/// 23.81 a second, but the pictures come 23.976 times. Told 23.81, the TV stayed at
/// 60.00 Hz instead of 59.94, and one picture every 8 s stayed too long.
fn film_rate(fps: f64) -> f64 {
    let length = 1000.0 / fps;
    if !length.is_finite() || (length - length.round()).abs() > 0.002 {
        return fps;
    }
    match length.round() as i64 {
        41 | 42 => 24000.0 / 1001.0,
        33 | 34 => 30000.0 / 1001.0,
        16 | 17 => 60000.0 / 1001.0,
        _ => fps,
    }
}

#[cfg(test)]
mod film_rate_tests {
    use super::film_rate;

    #[test]
    fn a_length_in_whole_milliseconds_is_not_the_rate() {
        for (told, made) in [
            (23.809524, 23.976),
            (24.390244, 23.976),
            (30.30303, 29.97),
            (58.823529, 59.94),
        ] {
            assert!((film_rate(told) - made).abs() < 0.001, "{told}");
        }
    }

    #[test]
    fn real_rates_stay() {
        for fps in [23.976024, 24.0, 25.0, 29.97003, 30.0, 50.0, 59.94006, 60.0, 0.0] {
            assert_eq!(film_rate(fps), fps);
        }
    }
}

impl MpvClientHandle {
    pub fn recent_log_lines(&self) -> Vec<String> {
        self.log_ring.iter().map(|(_, line)| line.clone()).collect()
    }

    fn audio_output_mode(&self) -> String {
        let policy = *self.audio_policy.lock().unwrap();
        audio_output_mode_for_policy(policy).to_string()
    }

    fn is_audio_passthrough_failure(&self, details: &[String], message: &str) -> bool {
        let policy = *self.audio_policy.lock().unwrap();
        if !policy.passthrough || policy.dsp || policy.fallback_attempted {
            return false;
        }
        audio_passthrough_failure_text(details, message)
    }

    fn retry_audio_as_pcm(&mut self) -> Result<(), String> {
        let url = self
            .current_url
            .clone()
            .ok_or_else(|| "no active media for PCM audio fallback".to_string())?;
        let position = self
            .observed("time-pos")
            .and_then(|value| value.parse::<f64>().ok())
            .filter(|value| value.is_finite() && *value >= 0.0);
        {
            let mut policy = self.audio_policy.lock().unwrap();
            policy.fallback_attempted = true;
            policy.passthrough = false;
        }
        // `audio-spdif` is a runtime property in MPV. Clear it before the
        // replacement load so the same media item cannot re-enter bitstream
        // output while the retry is being prepared.
        self.command_args(&["set", "audio-spdif", ""])?;
        self.load(&url, position)
    }

    fn error_log_details(&self) -> Vec<String> {
        const MPV_LOG_LEVEL_WARN: c_int = 30;
        const MAX_LINES: usize = 6;
        const MAX_LINE_LEN: usize = 220;

        let mut skip_indices = std::collections::HashSet::new();
        for (i, (_, text)) in self.log_ring.iter().enumerate() {
            let Some(disp_filename) = text
                .strip_prefix("Can not open external file ")
                .and_then(|rest| rest.strip_suffix('.'))
            else {
                continue;
            };
            skip_indices.insert(i);
            if i > 0 {
                if let Some((_, prev_text)) = self.log_ring.get(i - 1) {
                    if prev_text == &format!("Failed to open {disp_filename}.") {
                        skip_indices.insert(i - 1);
                    }
                }
            }
        }

        let mut lines: Vec<String> = Vec::new();
        for (i, (level, text)) in self.log_ring.iter().enumerate().rev() {
            if *level > MPV_LOG_LEVEL_WARN {
                continue;
            }
            if skip_indices.contains(&i) {
                continue;
            }
            let mut line = text.clone();
            if line.len() > MAX_LINE_LEN {
                let mut cut = MAX_LINE_LEN;
                while !line.is_char_boundary(cut) {
                    cut -= 1;
                }
                line.truncate(cut);
                line.push('…');
            }
            if lines.contains(&line) {
                continue;
            }
            lines.push(line);
            if lines.len() >= MAX_LINES {
                break;
            }
        }
        lines.reverse();
        lines
    }

    pub fn poll_events(&mut self) -> Vec<PlayerEvent> {
        let mut events = Vec::new();
        loop {
            let raw = unsafe { (self.api.mpv_wait_event)(self.handle, 0.0) };
            if raw.is_null() {
                break;
            }
            let event = unsafe { &*raw };
            match event.event_id {
                MPV_EVENT_NONE => break,
                MPV_EVENT_LOG_MESSAGE if !event.data.is_null() => {
                    let msg = unsafe { &*(event.data as *const MpvEventLogMessage) };
                    let prefix = cstr_or(msg.prefix, "unknown");
                    let level = cstr_or(msg.level, "unknown");
                    let text = cstr_or(msg.text, "");
                    let text = text.trim_end();
                    if !text.is_empty() {
                        let truehd_decode_noise =
                            text.contains("truehd: Stream parameters not seen; skipping frame");
                        match msg.log_level {
                            10 | 20 => log::error!("mpv [{prefix}] [{level}]: {text}"),
                            30 if truehd_decode_noise => {
                                log::debug!("mpv [{prefix}] [{level}]: {text}")
                            }
                            30 => log::warn!("mpv [{prefix}] [{level}]: {text}"),
                            _ => log::info!("mpv [{prefix}] [{level}]: {text}"),
                        }
                        if self.log_ring.len() >= 40 {
                            self.log_ring.pop_front();
                        }
                        self.log_ring.push_back((msg.log_level, text.to_string()));
                        // A sink that refuses bitstream kills audio without ending
                        // the file, so the end-of-file fallback below never sees it.
                        // Tizen surround PCM: mpv stepped its channel/bit ladder down;
                        // the same item again at the same point (at most 3 times).
                        if text.contains("the TV refused this audio") && self.audio_refusals < 3 {
                            self.audio_refusals += 1;
                            if let Some(url) = self.current_url.clone() {
                                let position = self
                                    .observed("time-pos")
                                    .and_then(|value| value.parse::<f64>().ok())
                                    .filter(|value| value.is_finite() && *value >= 0.0);
                                log::warn!("mpv: the TV refused the audio format; reopening with less");
                                self.skip_end_error = true;
                                if let Err(error) = self.load(&url, position) {
                                    log::warn!("mpv audio reopen failed: {error}");
                                }
                            }
                        }
                        let ao_line = format!("{prefix}: {text}");
                        if msg.log_level <= 30 && self.is_audio_passthrough_failure(&[], &ao_line) {
                            match self.retry_audio_as_pcm() {
                                Ok(()) => log::warn!(
                                    "mpv audio output rejected passthrough; retrying as decoded PCM"
                                ),
                                Err(error) => {
                                    log::warn!("mpv PCM audio fallback failed: {error}")
                                }
                            }
                        }
                    }
                }
                MPV_EVENT_START_FILE if self.replacing == Replacing::Taken => {
                    self.replacing = Replacing::Started;
                }
                MPV_EVENT_FILE_LOADED => events.push(PlayerEvent::FileLoaded),
                MPV_EVENT_END_FILE if !event.data.is_null() => {
                    let end_file = unsafe { &*(event.data as *const MpvEventEndFile) };
                    if std::mem::take(&mut self.skip_end_error) {
                        log::info!("mpv: the refused-audio file ended; the reopen goes on");
                        continue;
                    }
                    if end_file.reason == MPV_END_FILE_REASON_ERROR {
                        let details = self.error_log_details();
                        let base_message = self.api.error_string(end_file.error);
                        if self.is_audio_passthrough_failure(&details, &base_message) {
                            match self.retry_audio_as_pcm() {
                                Ok(()) => {
                                    log::warn!(
                                        "mpv passthrough failed; transparently retrying as decoded PCM"
                                    );
                                    continue;
                                }
                                Err(error) => {
                                    log::warn!("mpv PCM audio retry failed: {error}");
                                }
                            }
                        }
                        self.failed = Some(FailedFile {
                            message: base_message,
                            details,
                            error_code: end_file.error,
                            url: self.current_url.clone(),
                        });
                        if !self.ask(LAST_ERROR_REPLY_ID, "last-error/message") {
                            events.extend(self.tell_failure(None));
                        }
                    } else if end_file.reason == MPV_END_FILE_REASON_EOF {
                        events.push(PlayerEvent::EndFile {
                            eof: true,
                            error: None,
                        });
                    }
                }
                MPV_EVENT_PROPERTY_CHANGE if !event.data.is_null() => {
                    let property = unsafe { &*(event.data as *const MpvEventProperty) };
                    if event.reply_userdata == PAUSE_OBSERVE_ID
                        && property.format == MPV_FORMAT_FLAG
                        && !property.data.is_null()
                    {
                        let paused = unsafe { *(property.data as *const c_int) } != 0;
                        events.push(PlayerEvent::PauseChanged(paused));
                    }
                    if event.reply_userdata == TRACK_LIST_OBSERVE_ID {
                        let node = unsafe { tracks::read_property(property) };
                        *self.tracks.lock().unwrap() = tracks::parse(&node);
                        self.tracks_version.fetch_add(1, Ordering::Relaxed);
                    }
                    if event.reply_userdata == CHAPTER_LIST_OBSERVE_ID {
                        let node = unsafe { tracks::read_property(property) };
                        self.chapters = tracks::parse_chapters(&node);
                        self.chapters_changed = true;
                    }
                    if (STATIC_OBSERVE_BASE
                        ..STATIC_OBSERVE_BASE + STATIC_OBSERVE_PROPERTIES.len() as u64)
                        .contains(&event.reply_userdata)
                    {
                        let index = (event.reply_userdata - STATIC_OBSERVE_BASE) as usize;
                        let value =
                            if property.format == MPV_FORMAT_STRING && !property.data.is_null() {
                                let value = unsafe { *(property.data as *const *const c_char) };
                                (!value.is_null()).then(|| unsafe {
                                    CStr::from_ptr(value).to_string_lossy().into_owned()
                                })
                            } else {
                                None
                            };
                        self.static_properties
                            .insert(STATIC_OBSERVE_PROPERTIES[index].to_string(), value);
                    }
                }
                MPV_EVENT_GET_PROPERTY_REPLY if !event.data.is_null() => {
                    let property = unsafe { &*(event.data as *const MpvEventProperty) };
                    // Only the answer to the last choice: an earlier one does not know
                    // of the choices still on their way.
                    let choice = self.choices.load(Ordering::Relaxed);
                    if event.reply_userdata == TRACK_LIST_REPLY_BASE + choice && event.error >= 0 {
                        let tracks = tracks::parse(&unsafe { tracks::read_property(property) });
                        let mut shown = self.tracks.lock().unwrap();
                        if *shown != tracks {
                            *shown = tracks;
                            self.tracks_version.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                    if event.reply_userdata == LAST_ERROR_REPLY_ID {
                        let said = (event.error >= 0
                            && property.format == MPV_FORMAT_STRING
                            && !property.data.is_null())
                        .then(|| unsafe { *(property.data as *const *const c_char) })
                        .map(|text| cstr_or(text, "").into_owned())
                        .filter(|text| !text.is_empty());
                        events.extend(self.tell_failure(said));
                    }
                    let name = event
                        .reply_userdata
                        .checked_sub(DIAGNOSTIC_REPLY_BASE)
                        .and_then(|index| DIAGNOSTIC_PROPERTIES.get(index as usize));
                    if let Some(name) = name {
                        let text = (event.error >= 0
                            && property.format == MPV_FORMAT_STRING
                            && !property.data.is_null())
                        .then(|| unsafe { *(property.data as *const *const c_char) })
                        .filter(|text| !text.is_null())
                        .map(|text| unsafe { CStr::from_ptr(text).to_string_lossy().into_owned() });
                        self.diagnostics.insert(name, text);
                    }
                }
                MPV_EVENT_COMMAND_REPLY => {
                    let asked = self.asked.lock().unwrap().remove(&event.reply_userdata);
                    match asked {
                        Some(Asked::Thumbnail(time)) => {
                            let picture = (event.error >= 0 && !event.data.is_null())
                                .then(|| unsafe { &*(event.data as *const MpvEventCommand) })
                                .and_then(|reply| unsafe {
                                    super::commands::read_thumbnail(&reply.result)
                                });
                            self.thumbnails.push_back((time, picture));
                        }
                        Some(Asked::Load) if event.error >= 0 => {
                            self.replacing = Replacing::Taken;
                        }
                        Some(Asked::Load) => events.push(PlayerEvent::EndFile {
                            eof: false,
                            error: Some(self.api.error_string(event.error)),
                        }),
                        Some(Asked::Command(name)) if event.error < 0 => log::warn!(
                            "mpv command failed: {name}: {}",
                            self.api.error_string(event.error)
                        ),
                        _ => {}
                    }
                }
                // Of the file being replaced: it must not use up the resume point.
                MPV_EVENT_PLAYBACK_RESTART if self.replacing != Replacing::Started => {}
                MPV_EVENT_PLAYBACK_RESTART => {
                    events.push(PlayerEvent::PlaybackRestart);
                    self.frame_state
                        .video_started
                        .store(true, Ordering::Release);
                    self.unpause_when_ready();
                }
                _ => {}
            }
        }
        self.restore_audio_only();
        events
    }

    fn restore_audio_only(&mut self) {
        #[cfg(target_os = "windows")]
        {
            if !self
                .frame_state
                .muted_until_first_frame
                .load(Ordering::Acquire)
            {
                return;
            }
            let (has_video_track, track_list_ready) = self.track_list_status();
            if track_list_ready
                && !has_video_track
                && self
                    .frame_state
                    .muted_until_first_frame
                    .compare_exchange(true, false, Ordering::AcqRel, Ordering::Acquire)
                    .is_ok()
            {
                let mute = if self.frame_state.restore_mute_value.load(Ordering::Acquire) {
                    "yes"
                } else {
                    "no"
                };
                let _ = self.command_args(&["set", "mute", mute]);
            }
        }
    }

    /// Whether there is a video track, and whether the tracks are known.
    pub(super) fn track_list_status(&self) -> (bool, bool) {
        let tracks = self.tracks.lock().unwrap();
        let video = tracks.iter().any(|track| track.kind == "video");
        (video, !tracks.is_empty())
    }

    pub(super) fn unpause_when_ready(&mut self) {
        if self.pending_unpause
            && !self.hold_unpause
        {
            self.pending_unpause = false;
            let _ = self.command_args(&["set", "pause", "no"]);
        }
    }

    fn tell_failure(&mut self, said: Option<String>) -> Option<PlayerEvent> {
        let failed = self.failed.take()?;
        let mut message = said.unwrap_or(failed.message);
        let log_tail = failed.details.join("\n");
        if !log_tail.is_empty() {
            message.push('\n');
            message.push_str(&log_tail);
        }
        crate::report_playback_error(crate::PlaybackError {
            message: message.clone(),
            error_code: failed.error_code,
            url: failed.url,
            log_tail,
        });
        Some(PlayerEvent::EndFile {
            eof: false,
            error: Some(message),
        })
    }

    pub fn status(&self) -> PlayerStatus {
        let (has_video_track, track_list_ready) = self.track_list_status();
        PlayerStatus {
            loaded: self.frame_state.loaded.load(Ordering::Acquire),
            path: self.observed("path"),
            media_title: self.observed("media-title"),
            time_pos: self.observed("time-pos"),
            duration: self.observed("duration"),
            percent_pos: self.observed("percent-pos"),
            pause: self.observed("pause"),
            mute: self.observed("mute"),
            volume: self.observed("volume"),
            core_idle: self.observed("core-idle"),
            eof_reached: self.observed("eof-reached"),
            vo_configured: self.observed("vo-configured"),
            video_codec: self.observed("video-codec"),
            video_format: self.observed("video-format"),
            width: self.observed("width"),
            height: self.observed("height"),
            cache_speed: self.observed("cache-speed"),
            demuxer_cache_duration: self.observed("demuxer-cache-duration"),
            hwdec_current: self.observed("hwdec-current"),
            fps: self.observed("estimated-vf-fps"),
            frame_drop_count: self.answer("frame-drop-count"),
            decoder_frame_drop_count: self.answer("decoder-frame-drop-count"),
            avsync: self.answer("avsync"),
            video_bitrate: self.answer("video-bitrate"),
            audio_bitrate: self.answer("audio-bitrate"),
            audio_codec: self.observed("audio-codec-name"),
            audio_samplerate: self.observed("audio-params/samplerate"),
            audio_channels: self.observed("audio-params/channels"),
            audio_output_mode: Some(self.audio_output_mode()),
            color_primaries: self.observed("video-params/primaries"),
            color_matrix: self.observed("video-params/colormatrix"),
            color_gamma: self.observed("video-params/gamma"),
            video_out_primaries: self.observed("video-out-params/primaries"),
            video_out_matrix: self.observed("video-out-params/colormatrix"),
            video_out_gamma: self.observed("video-out-params/gamma"),
            sig_peak: self.observed("video-params/sig-peak"),
            hdr_active: false,
            container_fps: self.observed("container-fps"),
            display_fps: self.observed("display-fps"),
            mistimed_frame_count: self.answer("mistimed-frame-count"),
            vo_delayed_frame_count: self.answer("vo-delayed-frame-count"),
            paused_for_cache: self.observed("paused-for-cache"),
            cache_buffering_state: self.observed("cache-buffering-state"),
            seeking: self.observed("seeking"),
            file_format: self.observed("file-format"),
            frames_rendered: self.frame_state.frames_rendered.load(Ordering::Relaxed),
            first_frame_presented: self
                .frame_state
                .first_frame_presented
                .load(Ordering::Acquire),
            has_video_track,
            track_list_ready,
        }
    }

    /// The value mpv last reported by itself; None until its first report.
    /// Asking mpv instead held the UI thread while the core was busy.
    pub(super) fn observed(&self, name: &str) -> Option<String> {
        self.static_properties.get(name).cloned().flatten()
    }

    /// Asks mpv for a property without waiting; the answer comes with the events.
    fn ask(&self, id: u64, name: &str) -> bool {
        self.ask_as(id, name, MPV_FORMAT_STRING)
    }

    pub(super) fn ask_as(&self, id: u64, name: &str, format: c_int) -> bool {
        let Ok(name) = CString::new(name) else {
            return false;
        };
        unsafe { (self.api.mpv_get_property_async)(self.handle, id, name.as_ptr(), format) >= 0 }
    }

    /// Asks mpv for the log's numbers without waiting; the answers arrive with
    /// the events. Reading them directly held the UI thread, and with it the
    /// picture, until mpv's core had time.
    pub fn ask_diagnostics(&self) {
        self.ask_for(LOG_DIAGNOSTICS);
    }

    /// The same for everything `status` and `answer` tell. Answers from long
    /// ago are forgotten, not shown.
    pub fn ask_stats(&mut self) {
        let now = std::time::Instant::now();
        let before = self.stats_asked.lock().unwrap().replace(now);
        if before.is_none_or(|at| now - at > std::time::Duration::from_secs(5)) {
            for name in &DIAGNOSTIC_PROPERTIES[LOG_DIAGNOSTICS..] {
                self.diagnostics.remove(name);
            }
        }
        self.ask_for(DIAGNOSTIC_PROPERTIES.len() - DIALOGUE_PROPERTIES - 1);
    }

    fn ask_for(&self, count: usize) {
        for (index, name) in DIAGNOSTIC_PROPERTIES[..count].iter().enumerate() {
            self.ask(DIAGNOSTIC_REPLY_BASE + index as u64, name);
        }
    }

    /// The last answer to `ask_stats`.
    pub fn answer(&self, name: &str) -> Option<String> {
        self.diagnostic(name).map(str::to_owned)
    }

    /// The subtitle lines as mpv last told them, and asks for the next ones.
    pub fn dialogue(&self) -> Option<String> {
        let from = DIAGNOSTIC_PROPERTIES.len() - DIALOGUE_PROPERTIES;
        let names = &DIAGNOSTIC_PROPERTIES[from..];
        for (index, name) in names.iter().enumerate() {
            self.ask(DIAGNOSTIC_REPLY_BASE + (from + index) as u64, name);
        }
        names
            .iter()
            .filter_map(|name| self.answer(name))
            .find(|text| !text.is_empty())
    }

    /// Every subtitle line mpv has read so far, as JSON. Asks for them and does not wait:
    /// to be called until they are there.
    pub fn subtitle_lines(&mut self) -> Option<String> {
        let now = std::time::Instant::now();
        let waited = self.lines_asked.map(|at| now - at);
        let long_ago = waited.is_none_or(|waited| waited > std::time::Duration::from_secs(2));
        if let Some(Some(lines)) = self.diagnostics.remove(SUBTITLE_LINES)
            && !long_ago
        {
            self.lines_asked = None;
            return Some(lines);
        }
        if long_ago {
            self.lines_asked = Some(now);
            let index = DIAGNOSTIC_PROPERTIES.len() - DIALOGUE_PROPERTIES - 1;
            self.ask(DIAGNOSTIC_REPLY_BASE + index as u64, SUBTITLE_LINES);
        }
        None
    }

    /// The second subtitle track as mpv last reported it; does not wait.
    pub fn secondary_subtitle(&self) -> Option<String> {
        self.observed("secondary-sid")
    }

    pub fn track_count(&self) -> usize {
        self.tracks.lock().unwrap().len()
    }

    /// The last answer to `ask_diagnostics`.
    pub fn diagnostic(&self, name: &str) -> Option<&str> {
        self.diagnostics.get(name)?.as_deref()
    }

    /// The file's frame rate, once mpv has told it; does not wait.
    /// Pictures a second as the film was made, also when the file only has it rounded.
    pub fn frame_rate(&self) -> Option<f64> {
        self.static_properties
            .get("container-fps")?
            .as_deref()?
            .parse()
            .ok()
            .map(film_rate)
    }

    pub fn fast_position_status(&self) -> PlayerPositionStatus {
        PlayerPositionStatus {
            time_pos: self.observed("time-pos"),
            percent_pos: self.observed("percent-pos"),
            cache_speed: self.observed("cache-speed"),
            demuxer_cache_duration: self.observed("demuxer-cache-duration"),
            frame_drop_count: None,
            decoder_frame_drop_count: None,
            avsync: None,
            video_bitrate: None,
            audio_bitrate: None,
            mistimed_frame_count: None,
            vo_delayed_frame_count: None,
            paused_for_cache: self.observed("paused-for-cache"),
            cache_buffering_state: self.observed("cache-buffering-state"),
            seeking: self.observed("seeking"),
            frames_rendered: self.frame_state.frames_rendered.load(Ordering::Relaxed),
        }
    }

    pub fn stats_position_status(&self) -> PlayerPositionStatus {
        let mut status = self.fast_position_status();
        status.frame_drop_count = self.answer("frame-drop-count");
        status.decoder_frame_drop_count = self.answer("decoder-frame-drop-count");
        status.avsync = self.answer("avsync");
        status.video_bitrate = self.answer("video-bitrate");
        status.audio_bitrate = self.answer("audio-bitrate");
        status.mistimed_frame_count = self.answer("mistimed-frame-count");
        status.vo_delayed_frame_count = self.answer("vo-delayed-frame-count");
        status
    }

    pub fn cached_static_status(&self) -> PlayerStaticStatus {
        let property = |name: &str| self.static_properties.get(name).cloned().flatten();
        let (has_video_track, track_list_ready) = self.track_list_status();
        PlayerStaticStatus {
            loaded: self.frame_state.loaded.load(Ordering::Acquire),
            path: property("path"),
            media_title: property("media-title"),
            duration: property("duration"),
            pause: property("pause"),
            mute: property("mute"),
            volume: property("volume"),
            core_idle: property("core-idle"),
            eof_reached: property("eof-reached"),
            vo_configured: property("vo-configured"),
            video_codec: property("video-codec"),
            video_format: property("video-format"),
            width: property("width"),
            height: property("height"),
            hwdec_current: property("hwdec-current"),
            fps: property("estimated-vf-fps"),
            audio_codec: property("audio-codec-name"),
            audio_samplerate: property("audio-params/samplerate"),
            audio_channels: property("audio-params/channels"),
            audio_output_mode: Some(self.audio_output_mode()),
            color_primaries: property("video-params/primaries"),
            color_matrix: property("video-params/colormatrix"),
            color_gamma: property("video-params/gamma"),
            video_out_primaries: property("video-out-params/primaries"),
            video_out_matrix: property("video-out-params/colormatrix"),
            video_out_gamma: property("video-out-params/gamma"),
            sig_peak: property("video-params/sig-peak"),
            hdr_active: false,
            container_fps: property("container-fps"),
            display_fps: property("display-fps"),
            file_format: property("file-format"),
            first_frame_presented: self
                .frame_state
                .first_frame_presented
                .load(Ordering::Acquire),
            has_video_track,
            track_list_ready,
        }
    }

    /// Goes up with every report of the tracks.
    pub fn tracks_version(&self) -> u64 {
        self.tracks_version.load(Ordering::Relaxed)
    }

    /// The tracks as mpv last reported them; does not wait.
    pub fn track_options(&self, track_type: &str) -> Vec<PlayerTrackOption> {
        tracks::options(&self.tracks.lock().unwrap(), track_type)
    }

    /// Waits for mpv's core: not for the UI thread while something plays.
    pub fn query_property(&self, name: &str) -> Option<String> {
        self.get_string_property(name)
    }

    /// The chapters (seconds, title), if mpv reported them anew since the last call.
    pub fn take_chapters(&mut self) -> Option<Vec<(f64, String)>> {
        std::mem::take(&mut self.chapters_changed).then(|| {
            self.chapters
                .iter()
                .enumerate()
                .map(|(index, (start, title))| {
                    let title = title
                        .clone()
                        .unwrap_or_else(|| format!("Chapter {}", index + 1));
                    (*start, title)
                })
                .collect()
        })
    }

    pub fn get_string_property(&self, name: &str) -> Option<String> {
        let c_name = CString::new(name).ok()?;
        let mut value: *mut c_char = ptr::null_mut();
        let began = std::time::Instant::now();
        let result = blocking(|| unsafe {
            (self.api.mpv_get_property)(
                self.handle,
                c_name.as_ptr(),
                1,
                (&mut value as *mut *mut c_char).cast(),
            )
        });
        let took = began.elapsed().as_millis();
        if took >= 10 {
            log::warn!("mpv: reading {name} waited {took} ms");
        }
        if result < 0 || value.is_null() {
            return None;
        }
        let text = unsafe { CStr::from_ptr(value).to_string_lossy().into_owned() };
        unsafe { (self.api.mpv_free)(value.cast()) };
        Some(text)
    }
}

fn cstr_or<'a>(ptr: *const c_char, fallback: &'a str) -> std::borrow::Cow<'a, str> {
    if ptr.is_null() {
        return fallback.into();
    }
    unsafe { CStr::from_ptr(ptr) }.to_string_lossy()
}

#[cfg(test)]
mod tests {
    use super::{audio_output_mode_for_policy, audio_passthrough_failure_text, cstr_or};
    use crate::MpvAudioPolicyState;

    #[test]
    fn recognizes_audio_sink_bitstream_failures_only() {
        assert!(audio_passthrough_failure_text(
            &["AO: [audiotrack] spdif format not supported".to_string()],
            "error opening audio output"
        ));
        assert!(!audio_passthrough_failure_text(
            &["audio output is ready".to_string()],
            "playback ended"
        ));
        assert!(!audio_passthrough_failure_text(
            &["video decoder failed".to_string()],
            "decoder error"
        ));
        assert!(!audio_passthrough_failure_text(
            vec![
                "audio output is ready".to_string(),
                "video decoder failed".to_string(),
            ]
            .as_slice(),
            "decoder error"
        ));
    }

    #[test]
    fn reports_runtime_audio_output_path() {
        assert_eq!(
            audio_output_mode_for_policy(MpvAudioPolicyState {
                passthrough: true,
                dsp: false,
                fallback_attempted: false,
            }),
            "passthrough"
        );
        assert_eq!(
            audio_output_mode_for_policy(MpvAudioPolicyState {
                passthrough: false,
                dsp: false,
                fallback_attempted: true,
            }),
            "pcm_fallback"
        );
        assert_eq!(
            audio_output_mode_for_policy(MpvAudioPolicyState {
                passthrough: false,
                dsp: true,
                fallback_attempted: false,
            }),
            "pcm_dsp"
        );
    }

    #[test]
    fn null_pointer_yields_fallback() {
        assert_eq!(cstr_or(std::ptr::null(), "unknown"), "unknown");
    }

    #[test]
    fn invalid_utf8_is_replaced_not_rejected() {
        let bytes = b"ab\xffcd\0";
        assert_eq!(cstr_or(bytes.as_ptr().cast(), ""), "ab\u{fffd}cd");
    }
}
