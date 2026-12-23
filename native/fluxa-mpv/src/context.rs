use super::*;

unsafe extern "C" fn notify_render_update(data: *mut c_void) {
    let state = unsafe { &*data.cast::<MpvFrameState>() };
    state.render_update.store(true, Ordering::Release);
    if let Ok(waker) = state.waker.lock()
        && let Some(thread) = waker.as_ref()
    {
        thread.unpark();
    }
}

impl MpvRenderState {
    #[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
    pub fn needs_vulkan_context(&self) -> bool {
        self.render_context.is_null()
    }

    #[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
    pub fn vulkan_frame_ready(&self) -> bool {
        if self.render_context.is_null() {
            return false;
        }
        let update_flags = unsafe { (self.api.mpv_render_context_update)(self.render_context) };
        update_flags & MPV_RENDER_UPDATE_FRAME != 0
    }

    #[cfg(target_os = "windows")]
    pub fn needs_d3d11_context(&self) -> bool {
        self.render_context.is_null()
    }

    pub fn reset_render_context(&mut self) {
        if self.render_context.is_null() {
            return;
        }
        unsafe {
            (self.api.mpv_render_context_free)(self.render_context);
        }
        self.render_context = ptr::null_mut();
        self.frame_state
            .frame_ready_to_restore_audio
            .store(false, Ordering::Release);
    }

    pub fn set_icc_profile(&self, data: &[u8]) -> Result<(), String> {
        if self.render_context.is_null() {
            return Err("render context not created yet".to_string());
        }
        let byte_array = MpvByteArray {
            data: data.as_ptr(),
            size: data.len(),
        };
        let param = MpvRenderParam {
            param_type: MPV_RENDER_PARAM_ICC_PROFILE,
            data: (&byte_array as *const MpvByteArray) as *mut c_void,
        };
        let result =
            unsafe { (self.api.mpv_render_context_set_parameter)(self.render_context, param) };
        if result < 0 {
            Err(format!(
                "failed to set ICC profile: {}",
                self.api.error_string(result)
            ))
        } else {
            Ok(())
        }
    }

    /// Colours to change in pictures drawn into YUV targets: `size` points per
    /// axis (0: none). On the drawing thread.
    pub fn set_color_table(&self, size: u32, scale: f32, texels: &[u32]) -> Result<(), String> {
        #[repr(C)]
        struct ColorTable {
            size: std::ffi::c_int,
            scale: f32,
            texels: *const u32,
        }
        const FLUXA_COLOR_TABLE: std::ffi::c_int = 1000;
        if self.render_context.is_null() || texels.len() != (size as usize).pow(3) {
            return Err("no render context, or a wrong size".to_string());
        }
        let table = ColorTable { size: size as _, scale, texels: texels.as_ptr() };
        let param = MpvRenderParam {
            param_type: FLUXA_COLOR_TABLE as _,
            data: (&table as *const ColorTable) as *mut c_void,
        };
        let result =
            unsafe { (self.api.mpv_render_context_set_parameter)(self.render_context, param) };
        if result < 0 { Err(self.api.error_string(result)) } else { Ok(()) }
    }

    /// The levels of black and white in YUV targets, 16 and 235 unless set. On the
    /// drawing thread.
    pub fn set_yuv_levels(&self, black: f32, white: f32) -> Result<(), String> {
        const FLUXA_YUV_LEVELS: std::ffi::c_int = 1001;
        if self.render_context.is_null() {
            return Err("no render context".to_string());
        }
        let levels = [black, white];
        let param = MpvRenderParam {
            param_type: FLUXA_YUV_LEVELS as _,
            data: levels.as_ptr() as *mut c_void,
        };
        let result =
            unsafe { (self.api.mpv_render_context_set_parameter)(self.render_context, param) };
        if result < 0 { Err(self.api.error_string(result)) } else { Ok(()) }
    }

    /// Draws the next frame's subtitles while no target is free for it. On the
    /// drawing thread. Whether there was something to draw.
    pub fn prepare_next_frame(&self) -> bool {
        const FLUXA_PREPARE: std::ffi::c_int = 1002;
        if self.render_context.is_null() {
            return false;
        }
        let param = MpvRenderParam { param_type: FLUXA_PREPARE as _, data: std::ptr::null_mut() };
        unsafe { (self.api.mpv_render_context_set_parameter)(self.render_context, param) > 0 }
    }

    pub fn create_opengl_context(&mut self, get_proc_address: GlProcAddress) -> Result<(), String> {
        self.create_opengl_context_with(get_proc_address, false)
    }

    /// With advanced control, mpv may ask the drawing thread for work (such as
    /// buffers the decoder writes straight into: direct rendering) and wait
    /// for it, so only a thread that answers every update at once may use it.
    pub fn create_opengl_context_with(
        &mut self,
        get_proc_address: GlProcAddress,
        advanced: bool,
    ) -> Result<(), String> {
        let api_type = CString::new("opengl").unwrap();
        let mut init = MpvOpenGlInitParams {
            get_proc_address,
            get_proc_address_ctx: ptr::null_mut(),
        };
        let mut advanced_control: c_int = c_int::from(advanced);
        let mut params = [
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_API_TYPE,
                data: api_type.as_ptr() as *mut c_void,
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_OPENGL_INIT_PARAMS,
                data: (&mut init as *mut MpvOpenGlInitParams).cast(),
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_ADVANCED_CONTROL,
                data: (&mut advanced_control as *mut c_int).cast(),
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_INVALID,
                data: ptr::null_mut(),
            },
        ];
        let mut context: *mut MpvRenderContext = ptr::null_mut();
        let result = unsafe {
            (self.api.mpv_render_context_create)(&mut context, self.handle, params.as_mut_ptr())
        };
        if result < 0 || context.is_null() {
            return Err(format!(
                "mpv OpenGL render context failed: {}",
                self.api.error_string(result)
            ));
        }
        self.render_context = context;
        if let Some(set_callback) = self.api.mpv_render_context_set_update_callback {
            // The render context is freed before this Arc is dropped.
            unsafe {
                set_callback(
                    context,
                    Some(notify_render_update),
                    Arc::as_ptr(&self.frame_state).cast_mut().cast(),
                );
            }
        }
        Ok(())
    }

    pub fn opengl_update_pending(&self) -> bool {
        self.api.mpv_render_context_set_update_callback.is_none()
            || self.frame_state.render_update.load(Ordering::Acquire)
    }

    /// Wakes this thread (with unpark) whenever mpv has a new frame to draw.
    pub fn wake_on_update(&self, thread: Option<std::thread::Thread>) {
        if let Ok(mut waker) = self.frame_state.waker.lock() {
            *waker = thread;
        }
    }

    pub fn take_opengl_update(&self) -> bool {
        self.api.mpv_render_context_set_update_callback.is_none()
            || self.frame_state.render_update.swap(false, Ordering::AcqRel)
    }

    /// Runs mpv's pending render-thread requests (direct rendering buffers among
    /// them) without drawing, and keeps the update for the next pass. For when
    /// no target is free: dropping the update instead left the decoder waiting
    /// for a buffer until some other update came (a 35 s freeze on the TV).
    pub fn service_opengl_requests(&self) {
        if !self.render_context.is_null() {
            unsafe { (self.api.mpv_render_context_update)(self.render_context) };
        }
        self.frame_state.render_update.store(true, Ordering::Release);
    }

    pub(super) fn create_software_context(&mut self) -> Result<(), String> {
        let api_type = CString::new("sw").unwrap();
        let mut params = [
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_API_TYPE,
                data: api_type.as_ptr() as *mut c_void,
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_INVALID,
                data: ptr::null_mut(),
            },
        ];
        let mut context: *mut MpvRenderContext = ptr::null_mut();
        let result = unsafe {
            (self.api.mpv_render_context_create)(&mut context, self.handle, params.as_mut_ptr())
        };
        if result < 0 {
            Err(format!(
                "mpv software render context failed: {}",
                self.api.error_string(result)
            ))
        } else if context.is_null() {
            Err("mpv software render context returned null".to_string())
        } else {
            self.render_context = context;
            Ok(())
        }
    }

    #[cfg(any(target_os = "windows", target_os = "linux", target_os = "macos"))]
    pub fn create_vulkan_context(
        &mut self,
        instance: *mut c_void,
        phys_device: *mut c_void,
        device: *mut c_void,
        queue_graphics_index: u32,
        queue_graphics_count: u32,
        get_proc_address: *mut c_void,
        enabled_extension_ptrs: &[*const c_char],
        queue_lock: Option<VulkanQueueLock>,
    ) -> Result<(), String> {
        let api_type = CString::new("vulkan").unwrap();
        let mut init_params = MpvVulkanInitParams {
            instance,
            phys_device,
            device,
            get_proc_address,
            queue_graphics_index,
            queue_graphics_count,
            enabled_extensions: enabled_extension_ptrs.as_ptr(),
            num_enabled_extensions: enabled_extension_ptrs.len() as i32,
            features: ptr::null(),
            queue_transfer_index: 0,
            queue_transfer_count: 0,
            queue_compute_index: 0,
            queue_compute_count: 0,
            lock_queue: queue_lock.map(|l| l.lock),
            unlock_queue: queue_lock.map(|l| l.unlock),
            queue_ctx: ptr::null_mut(),
        };
        let mut params = [
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_API_TYPE,
                data: api_type.as_ptr() as *mut c_void,
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_VULKAN_INIT_PARAMS,
                data: (&mut init_params as *mut MpvVulkanInitParams).cast(),
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_INVALID,
                data: ptr::null_mut(),
            },
        ];
        let mut context: *mut MpvRenderContext = ptr::null_mut();
        let result = unsafe {
            (self.api.mpv_render_context_create)(&mut context, self.handle, params.as_mut_ptr())
        };
        if result < 0 {
            Err(format!(
                "mpv Vulkan render context failed: {}",
                self.api.error_string(result)
            ))
        } else if context.is_null() {
            Err("mpv Vulkan render context returned null".to_string())
        } else {
            self.render_context = context;
            Ok(())
        }
    }

    #[cfg(target_os = "windows")]
    pub fn create_d3d11_context(&mut self, device: *mut c_void) -> Result<(), String> {
        let api_type = CString::new("d3d11").unwrap();
        let mut init_params = MpvD3d11InitParams { device };
        let mut params = [
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_API_TYPE,
                data: api_type.as_ptr() as *mut c_void,
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_D3D11_INIT_PARAMS,
                data: (&mut init_params as *mut MpvD3d11InitParams).cast(),
            },
            MpvRenderParam {
                param_type: MPV_RENDER_PARAM_INVALID,
                data: ptr::null_mut(),
            },
        ];
        let mut context: *mut MpvRenderContext = ptr::null_mut();
        let result = unsafe {
            (self.api.mpv_render_context_create)(&mut context, self.handle, params.as_mut_ptr())
        };
        if result < 0 {
            Err(format!(
                "mpv D3D11 render context failed: {}",
                self.api.error_string(result)
            ))
        } else if context.is_null() {
            Err("mpv D3D11 render context returned null".to_string())
        } else {
            self.render_context = context;
            Ok(())
        }
    }

    pub(super) fn ensure_buffer(&mut self, width: i32, height: i32) {
        if self.width == width && self.height == height {
            return;
        }
        self.width = width;
        self.height = height;
        self.buffer
            .resize((width as usize) * (height as usize) * 4, 0);
    }
}
