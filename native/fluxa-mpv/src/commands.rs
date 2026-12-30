use super::*;

impl MpvClientHandle {
    pub fn command_string(&self, command: &str) -> Result<(), String> {
        let c_command = CString::new(command).map_err(|error| error.to_string())?;
        let result = blocking(|| unsafe {
            (self.api.mpv_command_string)(self.handle, c_command.as_ptr())
        });
        if result < 0 {
            Err(format!(
                "mpv command failed: {}",
                self.api.error_string(result)
            ))
        } else {
            Ok(())
        }
    }

    pub fn command(&self, args: &[&str]) -> Result<(), String> {
        let c_args = args
            .iter()
            .map(|arg| CString::new(*arg).map_err(|error| error.to_string()))
            .collect::<Result<Vec<_>, _>>()?;
        let mut raw_args = c_args.iter().map(|arg| arg.as_ptr()).collect::<Vec<_>>();
        raw_args.push(ptr::null());

        let result = blocking(|| unsafe {
            (self.api.mpv_command)(self.handle, raw_args.as_ptr())
        });
        if result < 0 {
            Err(format!(
                "mpv command failed: {}",
                self.api.error_string(result)
            ))
        } else {
            Ok(())
        }
    }

    /// Hands mpv a command without waiting for it. mpv runs these in the order
    /// they were sent; one that fails is named in the log. The commands that
    /// wait (`command`, `set_option`) can overtake them: do not mix the two.
    pub fn command_args(&self, args: &[&str]) -> Result<(), String> {
        self.send(args, Asked::Command(label(args))).map(|_| ())
    }

    pub(super) fn send(&self, args: &[&str], asked: Asked) -> Result<(), String> {
        let c_args = args
            .iter()
            .map(|arg| CString::new(*arg).map_err(|error| error.to_string()))
            .collect::<Result<Vec<_>, _>>()?;
        let mut raw_args = c_args.iter().map(|arg| arg.as_ptr()).collect::<Vec<_>>();
        raw_args.push(ptr::null());

        let id = self.next_async_command_id.fetch_add(1, Ordering::Relaxed);
        self.asked.lock().unwrap().insert(id, asked);
        let result = unsafe { (self.api.mpv_command_async)(self.handle, id, raw_args.as_ptr()) };
        if result < 0 {
            self.asked.lock().unwrap().remove(&id);
            Err(format!(
                "mpv async command failed: {}",
                self.api.error_string(result)
            ))
        } else {
            Ok(())
        }
    }

    pub fn set_log_level(&self, level: &str) -> Result<(), String> {
        let c_level = CString::new(level).map_err(|error| error.to_string())?;
        let result = unsafe { (self.api.mpv_request_log_messages)(self.handle, c_level.as_ptr()) };
        if result < 0 {
            Err(self.api.error_string(result))
        } else {
            Ok(())
        }
    }

    /// Asks for the picture at `time`; the answer comes with the events (see
    /// `take_thumbnail`).
    pub fn ask_thumbnail(&self, time: f64) -> bool {
        let time_arg = format!("{time:.3}");
        self.send(&["thumbnail", &time_arg], Asked::Thumbnail(time))
            .is_ok()
    }

    /// The oldest answer not taken yet: the time asked for, and the picture.
    pub fn take_thumbnail(&mut self) -> Option<(f64, Option<SeekThumbnail>)> {
        self.thumbnails.pop_front()
    }

    pub fn thumbnail_progress(&self) -> Option<(usize, usize)> {
        let number = |name| self.observed(name)?.parse::<usize>().ok();
        Some((number("thumbnail-info/done")?, number("thumbnail-info/count")?))
    }

    pub fn reload_thumbnails(&self) -> Result<(), String> {
        self.command_args(&["thumbnail-reload"])
    }

    /// Chooses a track (`aid`, `sid` or `secondary-sid`). `track_options` shows
    /// the choice at once, and what mpv made of it once that is known: it may refuse
    /// a track without calling it an error, and then reports no change either.
    pub fn select_track(&self, property: &str, id: &str) -> Result<(), String> {
        self.command_args(&["set", property, id])?;
        tracks::choose(&mut self.tracks.lock().unwrap(), property, id);
        let choice = self.choices.fetch_add(1, Ordering::Relaxed) + 1;
        self.ask_as(TRACK_LIST_REPLY_BASE + choice, "track-list", MPV_FORMAT_NODE);
        Ok(())
    }

    pub fn hold_start(&mut self, hold: bool) {
        self.hold_unpause = hold;
    }

    pub fn release_start(&mut self) {
        self.hold_unpause = false;
        self.unpause_when_ready();
    }

    pub fn set_option(&self, name: &str, value: &str) -> Result<(), String> {
        let c_name = CString::new(name).map_err(|error| error.to_string())?;
        let c_value = CString::new(value).map_err(|error| error.to_string())?;
        let result = blocking(|| unsafe {
            (self.api.mpv_set_option_string)(self.handle, c_name.as_ptr(), c_value.as_ptr())
        });
        if result < 0 {
            Err(format!(
                "mpv option '{name}' failed: {}",
                self.api.error_string(result)
            ))
        } else {
            Ok(())
        }
    }

    pub fn set_http_headers(&self, headers: &[(String, String)]) -> Result<(), String> {
        self.command_args(&["set", "http-header-fields", &header_fields(headers)])
    }

    pub fn apply_options(&self, options: &[(String, String)]) -> Result<(), String> {
        {
            let mut policy = self.audio_policy.lock().unwrap();
            let previous_passthrough = policy.passthrough;
            for (name, value) in options {
                match name.trim().to_ascii_lowercase().as_str() {
                    "audio-spdif" => policy.passthrough = !value.trim().is_empty(),
                    "af" => policy.dsp = !value.trim().is_empty(),
                    _ => {}
                }
            }
            if policy.dsp {
                policy.passthrough = false;
            }
            if policy.passthrough && !previous_passthrough {
                policy.fallback_attempted = false;
            }
        }
        for (name, value) in options {
            let result = if name == "glsl-shaders" {
                if value.is_empty() {
                    self.command_args(&["change-list", name, "clr", ""])
                } else {
                    self.command_args(&["change-list", name, "set", value])
                }
            } else {
                self.command_args(&["set", name, value])
            };
            if let Err(error) = result {
                log::warn!("mpv preference skipped: {error}");
            }
        }
        Ok(())
    }
}

/// What a command is called in the log: never its values, an address may be one.
fn label(args: &[&str]) -> String {
    match args {
        [verb @ ("set" | "cycle" | "add" | "change-list"), name, ..] => format!("{verb} {name}"),
        [name, ..] => (*name).to_owned(),
        [] => String::new(),
    }
}

pub(super) unsafe fn read_thumbnail(node: &MpvNode) -> Option<SeekThumbnail> {
    if node.format != MPV_FORMAT_NODE_MAP {
        return None;
    }
    let list = unsafe { node.data.list.as_ref()? };
    let (mut width, mut height, mut stride, mut time, mut exact) = (0, 0, 0, 0.0, false);
    let mut bytes: Option<&[u8]> = None;
    for index in 0..list.count.max(0) as usize {
        let key = unsafe { CStr::from_ptr(*list.keys.add(index)) }.to_bytes();
        let value = unsafe { &*list.values.add(index) };
        match key {
            b"w" => width = unsafe { value.data.int64 } as usize,
            b"h" => height = unsafe { value.data.int64 } as usize,
            b"stride" => stride = unsafe { value.data.int64 } as usize,
            b"time" => time = unsafe { value.data.double },
            b"exact" => exact = unsafe { value.data.flag } != 0,
            b"data" if value.format == MPV_FORMAT_BYTE_ARRAY => {
                let array = unsafe { value.data.bytes.as_ref()? };
                bytes = Some(unsafe { std::slice::from_raw_parts(array.data, array.size) });
            }
            _ => {}
        }
    }
    let bytes = bytes?;
    if width == 0 || height == 0 || stride < width * 4 || bytes.len() < stride * height {
        return None;
    }
    let mut rgba = Vec::with_capacity(width * height * 4);
    for row in bytes.chunks(stride).take(height) {
        for pixel in row[..width * 4].chunks_exact(4) {
            rgba.extend_from_slice(&[pixel[2], pixel[1], pixel[0], pixel[3]]);
        }
    }
    Some(SeekThumbnail {
        width,
        height,
        time,
        exact,
        rgba,
    })
}

pub(crate) fn header_fields(headers: &[(String, String)]) -> String {
    headers
        .iter()
        .map(|(key, value)| format!("{key}: {value}").replace(',', "\\,"))
        .collect::<Vec<_>>()
        .join(",")
}

#[cfg(test)]
mod tests {
    use super::label;

    #[test]
    fn the_log_never_names_an_address() {
        assert_eq!(label(&["set", "sid", "2"]), "set sid");
        assert_eq!(label(&["sub-add", "https://host/secret", "auto"]), "sub-add");
    }
}
