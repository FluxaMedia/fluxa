use super::*;

impl MpvRenderState {
    pub fn render_thumbnail(&mut self, width: i32, height: i32) -> Result<Vec<u8>, String> {
        if !self.frame_state.loaded.load(Ordering::Acquire) {
            return Err("not loaded".to_string());
        }
        if self.render_context.is_null() {
            self.create_software_context()?;
        }
        let width = width.clamp(2, 1920);
        let height = height.clamp(2, 1080);
        self.ensure_buffer(width, height);

        unsafe { (self.api.mpv_render_context_update)(self.render_context) };

        let mut size = [width, height];
        let format = CString::new("rgb0").unwrap();
        let mut stride = (width as usize) * 4;
        let mut params = [
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_SW_SIZE,
                data: size.as_mut_ptr().cast(),
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_SW_FORMAT,
                data: format.as_ptr() as *mut c_void,
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_SW_STRIDE,
                data: (&mut stride as *mut usize).cast(),
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_SW_POINTER,
                data: self.buffer.as_mut_ptr().cast(),
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_INVALID,
                data: ptr::null_mut(),
            },
        ];

        let result = unsafe {
            (self.api.mpv_render_context_render)(self.render_context, params.as_mut_ptr())
        };
        if result < 0 {
            return Err(format!(
                "mpv_render_context_render (thumbnail) failed: {}",
                self.api.error_string(result)
            ));
        }

        for alpha in self.buffer.iter_mut().skip(3).step_by(4) {
            *alpha = 255;
        }

        Ok(self.buffer.clone())
    }

    pub fn render_clip_frame(
        &mut self,
        width: i32,
        height: i32,
    ) -> Result<Option<Vec<u8>>, String> {
        if self.render_context.is_null() {
            return Err("render context not created yet".to_string());
        }
        let update_flags = unsafe { (self.api.mpv_render_context_update)(self.render_context) };
        if update_flags & MPV_RENDER_UPDATE_FRAME == 0 {
            return Ok(None);
        }
        self.render_thumbnail(width, height).map(Some)
    }

    pub fn render_frame(&mut self, width: i32, height: i32) -> Result<PlayerFrame, String> {
        if !self.frame_state.loaded.load(Ordering::Acquire) {
            return Err("player has not loaded media yet".to_string());
        }
        if self.render_context.is_null() {
            self.create_software_context()?;
        }
        let width = width.clamp(2, 1920);
        let height = height.clamp(2, 1080);
        self.ensure_buffer(width, height);

        let update_flags = unsafe { (self.api.mpv_render_context_update)(self.render_context) };

        let mut size = [width, height];
        let format = CString::new("rgb0").unwrap();
        let mut stride = (width as usize) * 4;
        let mut params = [
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_SW_SIZE,
                data: size.as_mut_ptr().cast(),
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_SW_FORMAT,
                data: format.as_ptr() as *mut c_void,
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_SW_STRIDE,
                data: (&mut stride as *mut usize).cast(),
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_SW_POINTER,
                data: self.buffer.as_mut_ptr().cast(),
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_INVALID,
                data: ptr::null_mut(),
            },
        ];

        self.note_frame();
        let result = unsafe {
            (self.api.mpv_render_context_render)(self.render_context, params.as_mut_ptr())
        };
        if result < 0 {
            return Err(format!(
                "mpv_render_context_render (sw) failed: {}",
                self.api.error_string(result)
            ));
        }

        for alpha in self.buffer.iter_mut().skip(3).step_by(4) {
            *alpha = 255;
        }

        if update_flags & MPV_RENDER_UPDATE_FRAME != 0 {
            self.frame_state
                .frames_rendered
                .fetch_add(1, Ordering::Relaxed);
            self.frame_state
                .frame_ready_to_restore_audio
                .store(true, Ordering::Release);
        }

        Ok(PlayerFrame {
            width,
            height,
            pixels_base64: general_purpose::STANDARD.encode(&self.buffer),
        })
    }

    #[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
    pub fn render_vulkan_frame(&mut self, image: &mut VulkanTargetImage) -> Result<(), String> {
        if self.render_context.is_null() {
            return Err("vulkan render context not created".to_string());
        }
        let update_flags = unsafe { (self.api.mpv_render_context_update)(self.render_context) };

        let mut ffi_image = MpvVulkanImageFfi {
            image: image.image,
            format: image.format,
            w: image.w,
            h: image.h,
            usage: image.usage,
            layout: image.layout,
            wait_semaphore: image.wait_semaphore,
            signal_semaphore: image.signal_semaphore,
        };
        let mut params = [
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_VULKAN_IMAGE,
                data: (&mut ffi_image as *mut MpvVulkanImageFfi).cast(),
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_INVALID,
                data: ptr::null_mut(),
            },
        ];
        self.note_frame();
        let result = unsafe {
            (self.api.mpv_render_context_render)(self.render_context, params.as_mut_ptr())
        };
        image.layout = ffi_image.layout;
        if result < 0 {
            return Err(format!(
                "mpv_render_context_render (vulkan) failed: {}",
                self.api.error_string(result)
            ));
        }
        if update_flags & MPV_RENDER_UPDATE_FRAME != 0 {
            self.frame_state
                .frames_rendered
                .fetch_add(1, Ordering::Relaxed);
            self.frame_state
                .frame_ready_to_restore_audio
                .store(true, Ordering::Release);
        }
        Ok(())
    }

    #[cfg(target_os = "windows")]
    pub fn render_d3d11_frame(
        &mut self,
        tex: *mut c_void,
        format: i32,
        width: i32,
        height: i32,
    ) -> Result<(), String> {
        if self.render_context.is_null() {
            return Err("d3d11 render context not created".to_string());
        }
        let update_flags = unsafe { (self.api.mpv_render_context_update)(self.render_context) };

        let mut target = MpvD3d11Target {
            tex,
            format,
            w: width,
            h: height,
        };
        let mut params = [
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_D3D11_TARGET,
                data: (&mut target as *mut MpvD3d11Target).cast(),
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_INVALID,
                data: ptr::null_mut(),
            },
        ];
        self.note_frame();
        let result = unsafe {
            (self.api.mpv_render_context_render)(self.render_context, params.as_mut_ptr())
        };
        if result < 0 {
            return Err(format!(
                "mpv_render_context_render (d3d11) failed: {}",
                self.api.error_string(result)
            ));
        }
        if update_flags & MPV_RENDER_UPDATE_FRAME != 0 {
            self.frame_state
                .frames_rendered
                .fetch_add(1, Ordering::Relaxed);
            self.frame_state
                .frame_ready_to_restore_audio
                .store(true, Ordering::Release);
        }
        Ok(())
    }

    pub fn render_opengl_frame(
        &mut self,
        fbo: u32,
        width: i32,
        height: i32,
    ) -> Result<bool, String> {
        self.render_opengl_target(fbo, width, height, 0)
    }

    /// Into a framebuffer that stores Y, U and V (GL_EXT_YUV_target). Fluxa's
    /// libmpv sets the format to 0 once it did; any other leaves it.
    pub fn render_opengl_yuv_frame(
        &mut self,
        fbo: u32,
        width: i32,
        height: i32,
    ) -> Result<bool, String> {
        self.render_opengl_target(fbo, width, height, c_int::from_le_bytes(*b"NV12"))
    }

    fn render_opengl_target(
        &mut self,
        fbo: u32,
        width: i32,
        height: i32,
        internal_format: c_int,
    ) -> Result<bool, String> {
        if self.render_context.is_null() {
            return Err("OpenGL render context not created".to_string());
        }
        let flags = unsafe { (self.api.mpv_render_context_update)(self.render_context) };
        if flags & MPV_RENDER_UPDATE_FRAME == 0 {
            return Ok(false);
        }
        let mut target = MpvOpenGlFbo {
            fbo: fbo as c_int,
            w: width,
            h: height,
            internal_format,
        };
        let mut block: c_int = 0;
        let mut params = [
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_OPENGL_FBO,
                data: (&mut target as *mut MpvOpenGlFbo).cast(),
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_BLOCK_FOR_TARGET_TIME,
                data: (&mut block as *mut c_int).cast(),
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_INVALID,
                data: ptr::null_mut(),
            },
        ];
        self.note_frame();
        let result = unsafe {
            (self.api.mpv_render_context_render)(self.render_context, params.as_mut_ptr())
        };
        if result < 0 {
            return Err(format!(
                "mpv_render_context_render (OpenGL) failed: {}",
                self.api.error_string(result)
            ));
        }
        if target.internal_format == -1 {
            // The TV has no picture for it: the last one stays. mpv must not
            // wait for this one to be shown.
            unsafe { (self.api.mpv_render_context_report_swap)(self.render_context) };
            return Ok(false);
        }
        if target.internal_format != 0 {
            return Err("mpv did not draw into the YUV picture".to_string());
        }
        self.frame_state
            .frames_rendered
            .fetch_add(1, Ordering::Relaxed);
        self.frame_state
            .frame_ready_to_restore_audio
            .store(true, Ordering::Release);
        Ok(true)
    }

    /// How long until the next video frame is due on screen (mpv's target
    /// time), if mpv has one: None for redraws, paused video or old libmpv.
    /// Also tells whether the TV shows the video itself, so that the picture
    /// only carries subtitles (a flag of Fluxa's libmpv).
    pub fn next_frame_due_in(&self) -> Option<(std::time::Duration, bool)> {
        const ON_TV_PLANE: u64 = 1 << 32;
        let (wait, flags) = self.next_frame_info()?;
        Some((wait, flags & ON_TV_PLANE != 0))
    }

    /// How long until the next timed frame is due, in ns; below 0 if that has passed.
    pub fn next_frame_due_in_ns(&self) -> Option<i64> {
        self.next_frame_wait().map(|(wait, _)| wait)
    }

    /// Whether the TV decodes the video of the next timed frame and hands its
    /// pictures to mpv (the "TV sync" settings).
    pub fn next_frame_decoded_by_tv(&self) -> bool {
        const DECODED_BY_TV: u64 = 1 << 33;
        self.next_frame_wait()
            .is_some_and(|(_, flags)| flags & DECODED_BY_TV != 0)
    }

    /// Whether a picture decoded on the processor waits to be drawn, due or not. The
    /// first one of a video has no time yet: that only comes with the sound.
    pub fn next_frame_from_processor(&self) -> bool {
        const FROM_PROCESSOR: u64 = 1 << 34;
        self.frame_info()
            .is_some_and(|(_, flags)| flags & FROM_PROCESSOR != 0)
    }

    /// When the picture drawn last is due. None if it was no new one.
    pub fn drawn_frame_due_at(&self) -> Option<std::time::Instant> {
        const MPV_RENDER_PARAM_FLUXA_DRAWN_TIME: c_int = 1002;
        if self.render_context.is_null() {
            return None;
        }
        let get_info = self.api.mpv_render_context_get_info;
        let mut time = 0i64;
        let param = MpvRenderParam {
            param_type: MPV_RENDER_PARAM_FLUXA_DRAWN_TIME,
            data: (&mut time as *mut i64).cast(),
        };
        if unsafe { get_info(self.render_context, param) } < 0 || time <= 0 {
            return None;
        }
        self.at(time)
    }

    /// Now, on mpv's clock and on ours. Asked again if something came in between.
    fn both_clocks(&self) -> Option<(i64, std::time::Instant)> {
        let mpv_now = self.api.mpv_get_time_ns;
        let mut best: Option<(std::time::Duration, i64, std::time::Instant)> = None;
        let mut first = None;
        for _ in 0..8 {
            let before = std::time::Instant::now();
            let time = unsafe { mpv_now(self.handle) };
            let apart = before.elapsed();
            first.get_or_insert(apart);
            if best.is_none_or(|(least, ..)| apart < least) {
                best = Some((apart, time, before));
            }
            if apart < std::time::Duration::from_micros(200) {
                break;
            }
        }
        let first = first?;
        if first > std::time::Duration::from_millis(3) {
            eprintln!("video path: {:.1} ms between two clocks, asked again", first.as_secs_f64() * 1e3);
        }
        best.map(|(_, time, before)| (time, before))
    }

    fn at(&self, target_time: i64) -> Option<std::time::Instant> {
        let (mpv_now, now) = self.both_clocks()?;
        let wait = target_time - mpv_now;
        if !(-500_000_000..1_000_000_000).contains(&wait) {
            return None;
        }
        let off = std::time::Duration::from_nanos(wait.unsigned_abs());
        if wait < 0 { now.checked_sub(off) } else { Some(now + off) }
    }

    /// When the next timed frame is due.
    pub fn next_frame_due_at(&self) -> Option<std::time::Instant> {
        let (target_time, flags) = self.frame_info()?;
        // As in next_frame_wait().
        if flags & 1 == 0 || flags & 6 != 0 || target_time <= 0 {
            return None;
        }
        self.at(target_time)
    }

    fn next_frame_info(&self) -> Option<(std::time::Duration, u64)> {
        let (wait, flags) = self.next_frame_wait()?;
        Some((std::time::Duration::from_nanos(u64::try_from(wait).ok()?), flags))
    }

    /// The target time and flags of the next frame, as mpv tells them.
    fn frame_info(&self) -> Option<(i64, u64)> {
        if self.render_context.is_null() {
            return None;
        }
        let get_info = self.api.mpv_render_context_get_info;
        #[repr(C)]
        struct FrameInfo {
            flags: u64,
            target_time: i64,
        }
        let mut info = FrameInfo { flags: 0, target_time: 0 };
        let param = MpvRenderParam {
            param_type: MPV_RENDER_PARAM_NEXT_FRAME_INFO,
            data: (&mut info as *mut FrameInfo).cast(),
        };
        if unsafe { get_info(self.render_context, param) } < 0 {
            return None;
        }
        Some((info.target_time, info.flags))
    }

    fn next_frame_wait(&self) -> Option<(i64, u64)> {
        let now_ns = self.api.mpv_get_time_ns;
        let (target_time, flags) = self.frame_info()?;
        // PRESENT (1), not REDRAW (2) or REPEAT (4): a new timed frame.
        if flags & 1 == 0 || flags & 6 != 0 || target_time <= 0 {
            return None;
        }
        // target_time is on mpv's nanosecond clock (vo_frame pts), not the
        // microsecond one the API notes name.
        let wait = target_time - unsafe { now_ns(self.handle) };
        (-500_000_000..1_000_000_000)
            .contains(&wait)
            .then_some((wait, flags))
    }

    fn note_frame(&self) {
        let mut info = MpvRenderFrameInfo {
            flags: 0,
            target_time: 0,
        };
        let param = MpvRenderParam {
            param_type: MPV_RENDER_PARAM_NEXT_FRAME_INFO,
            data: (&mut info as *mut MpvRenderFrameInfo).cast(),
        };
        let result = unsafe { (self.api.mpv_render_context_get_info)(self.render_context, param) };
        let redraw = info.flags & MPV_RENDER_FRAME_INFO_REDRAW != 0;
        if result >= 0
            && info.flags & MPV_RENDER_FRAME_INFO_PRESENT != 0
            && (!redraw || self.frame_state.video_started.load(Ordering::Acquire))
        {
            self.frame_state.video_shown.store(true, Ordering::Release);
        }
    }

    pub fn report_swap(&mut self) {
        if self.render_context.is_null() {
            return;
        }
        unsafe {
            (self.api.mpv_render_context_report_swap)(self.render_context);
        }
        if self
            .frame_state
            .frame_ready_to_restore_audio
            .load(Ordering::Acquire)
        {
            self.frame_state
                .first_frame_presented
                .store(true, Ordering::Release);
        }
        self.restore_audio_after_first_presented_frame();
    }

    #[cfg(target_os = "windows")]
    fn command_args(&self, args: &[&str]) -> Result<(), String> {
        let c_args = args
            .iter()
            .map(|arg| CString::new(*arg).map_err(|error| error.to_string()))
            .collect::<Result<Vec<_>, _>>()?;
        let mut raw_args = c_args.iter().map(|arg| arg.as_ptr()).collect::<Vec<_>>();
        raw_args.push(ptr::null());

        let result = unsafe { (self.api.mpv_command_async)(self.handle, 0, raw_args.as_ptr()) };
        if result < 0 {
            Err(format!(
                "mpv async command failed: {}",
                self.api.error_string(result)
            ))
        } else {
            Ok(())
        }
    }

    fn restore_audio_after_first_presented_frame(&mut self) {
        #[cfg(target_os = "windows")]
        {
            if !self
                .frame_state
                .frame_ready_to_restore_audio
                .load(Ordering::Acquire)
            {
                return;
            }
            if self
                .frame_state
                .muted_until_first_frame
                .compare_exchange(true, false, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                self.frame_state
                    .frame_ready_to_restore_audio
                    .store(false, Ordering::Release);
                let mute = if self.frame_state.restore_mute_value.load(Ordering::Acquire) {
                    "yes"
                } else {
                    "no"
                };
                let _ = self.command_args(&["set", "mute", mute]);
            }
        }
    }
}
