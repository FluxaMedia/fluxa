use super::*;

pub struct ArtworkFetcher {
    pub(super) client: reqwest::Client,
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) runtime: tokio::runtime::Runtime,
    pub(super) download_slots: Gate,
    pub(super) decode_slots: Gate,
    pub(super) hero_decode_slots: Gate,
    pub(super) animation_decode_slots: Gate,
    pub(super) prefetch_decode_slots: Gate,
    pub(super) read_slots: Gate,
    pub(super) sender: Sender<(
        String,
        [u32; 2],
        bool,
        Result<(PreparedImage, f32, [[u8; 3]; 2], std::sync::Arc<[f32]>, std::sync::Arc<[u8]>), String>,
    )>,
    pub(super) receiver: Receiver<(
        String,
        [u32; 2],
        bool,
        Result<(PreparedImage, f32, [[u8; 3]; 2], std::sync::Arc<[f32]>, std::sync::Arc<[u8]>), String>,
    )>,
    pub(super) landed: std::collections::VecDeque<(
        String,
        [u32; 2],
        bool,
        Result<(PreparedImage, f32, [[u8; 3]; 2], std::sync::Arc<[f32]>, std::sync::Arc<[u8]>), String>,
    )>,
    /// Covers both queued and active work, so repeated immediate-mode draws
    /// coalesce into one fetch instead of filling the queue with duplicates.
    pub(super) pending: HashMap<String, Arc<Ticket>>,
    pub(super) in_flight: HashSet<String>,
    pub(super) in_flight_prefetch: HashSet<String>,
    pub(super) queued: Vec<QueuedArtwork>,
    pub(super) next_sequence: u64,
    pub(super) epoch: u64,
    backdrop: Option<([u32; 2], String)>,
    pub(super) failed: HashMap<String, Instant>,
    pub(super) cache_dir: Option<PathBuf>,
}

#[derive(Clone)]
pub(super) struct QueuedArtwork {
    pub(super) key: String,
    pub(super) source_url: String,
    pub(super) target_size: [u32; 2],
    pub(super) priority: Priority,
    pub(super) sequence: u64,
    pub(super) epoch: u64,
    pub(super) animated: bool,
}

impl ArtworkFetcher {
    pub fn new(cache_dir: Option<PathBuf>, worker_threads: usize) -> Self {
        let (sender, receiver) = mpsc::channel();
        let decode_concurrency = worker_threads.clamp(2, 6);
        #[cfg(not(target_arch = "wasm32"))]
        let client = reqwest::Client::builder()
            .tls_certs_only(
                webpki_root_certs::TLS_SERVER_ROOT_CERTS
                    .iter()
                    .filter_map(|der| reqwest::Certificate::from_der(der).ok()),
            )
            .user_agent("Fluxa/1.0")
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(20))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        #[cfg(target_arch = "wasm32")]
        let client = reqwest::Client::new();
        #[cfg(not(target_arch = "wasm32"))]
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(worker_threads.max(1))
            .max_blocking_threads(decode_concurrency + 1 + MAX_CACHE_READS_IN_FLIGHT)
            .enable_all()
            .thread_name("fluxa-artwork")
            .on_thread_start(lower_thread_priority)
            .build()
            .expect("Fluxa artwork runtime must start");
        Self {
            client,
            #[cfg(not(target_arch = "wasm32"))]
            runtime,
            download_slots: Gate::new(MAX_DOWNLOADS_IN_FLIGHT),
            decode_slots: Gate::new(decode_concurrency),
            hero_decode_slots: Gate::new(2),
            animation_decode_slots: Gate::new(MAX_ANIMATION_DECODE_IN_FLIGHT),
            prefetch_decode_slots: Gate::new(MAX_PREFETCH_DECODE_IN_FLIGHT),
            read_slots: Gate::new(MAX_CACHE_READS_IN_FLIGHT),
            sender,
            receiver,
            landed: Default::default(),
            pending: HashMap::new(),
            in_flight: HashSet::new(),
            in_flight_prefetch: HashSet::new(),
            queued: Vec::new(),
            next_sequence: 0,
            epoch: 0,
            backdrop: None,
            failed: HashMap::new(),
            cache_dir,
        }
    }

    pub fn request(
        &mut self,
        source_url: Option<&str>,
        target_size: [u32; 2],
        priority: Priority,
    ) -> Option<String> {
        self.request_mode(source_url, target_size, priority, false)
    }

    pub fn request_animated(
        &mut self,
        source_url: Option<&str>,
        target_size: [u32; 2],
        priority: Priority,
    ) -> Option<String> {
        self.request_mode(source_url, target_size, priority, true)
    }

    pub fn prefetch_animated(
        &mut self,
        source_url: Option<&str>,
        target_size: [u32; 2],
    ) -> Option<String> {
        self.request_mode(source_url, target_size, Priority::Prefetch, true)
    }

    fn pass_over_backdrop(&mut self, key: &str, size: [u32; 2]) {
        let Some((previous_size, previous)) = self.backdrop.replace((size, key.to_owned())) else {
            return;
        };
        if previous == key || previous_size != size {
            return;
        }
        self.queued.retain(|queued| queued.key != previous);
        if self.in_flight.contains(&previous) {
            if let Some(ticket) = self.pending.get(&previous) {
                ticket.pass_over();
            }
        } else {
            self.pending.remove(&previous);
        }
    }

    pub(super) fn request_mode(
        &mut self,
        source_url: Option<&str>,
        target_size: [u32; 2],
        priority: Priority,
        animated: bool,
    ) -> Option<String> {
        let source_url = normalize_url(source_url?)?;
        let target_size = bounded_target(target_size);
        let raster_key = request_key(&source_url, target_size);
        let key = if animated {
            format!("{raster_key}#animated")
        } else {
            raster_key.clone()
        };
        if self
            .failed
            .get(&key)
            .is_some_and(|failed_at| failed_at.elapsed() < FAILED_REQUEST_RETRY_DELAY)
        {
            return Some(raster_key);
        }
        self.failed.remove(&key);
        if priority == Priority::Hero && !animated {
            self.pass_over_backdrop(&key, target_size);
        }

        if let Some(ticket) = self.pending.get(&key) {
            ticket.refresh(priority_rank(priority), self.epoch, self.next_sequence);
            if priority != Priority::Prefetch {
                self.in_flight_prefetch.remove(&key);
            }
            if let Some(queued) = self.queued.iter_mut().find(|queued| queued.key == key) {
                if priority_rank(priority) > priority_rank(queued.priority) {
                    queued.priority = priority;
                }
                queued.sequence = self.next_sequence;
                queued.epoch = self.epoch;
                self.next_sequence = self.next_sequence.wrapping_add(1);
            }
            return Some(key);
        }

        let ticket = Arc::new(Ticket::default());
        ticket.refresh(priority_rank(priority), self.epoch, self.next_sequence);
        self.pending.insert(key.clone(), ticket);
        let result_key = key.clone();
        let request = QueuedArtwork {
            key,
            source_url,
            target_size,
            priority,
            sequence: self.next_sequence,
            epoch: self.epoch,
            animated,
        };
        self.next_sequence = self.next_sequence.wrapping_add(1);
        if self.can_start(priority) {
            self.start_request(request);
        } else {
            self.queued.push(request);
        }
        Some(if animated { raster_key } else { result_key })
    }

    pub(super) fn start_request(&mut self, request: QueuedArtwork) {
        if request.priority == Priority::Prefetch {
            self.in_flight_prefetch.insert(request.key.clone());
        }
        self.in_flight.insert(request.key.clone());
        let ticket = self.pending.get(&request.key).cloned().unwrap_or_default();
        let download_slots = self.download_slots.clone();
        let sender = self.sender.clone();
        let client = self.client.clone();
        let cache_dir = self.cache_dir.clone();
        let decode_slots = if request.priority == Priority::Hero {
            self.hero_decode_slots.clone()
        } else {
            self.decode_slots.clone()
        };
        let animation_decode_slots = self.animation_decode_slots.clone();
        let prefetch_decode_slots = self.prefetch_decode_slots.clone();
        let read_slots = self.read_slots.clone();
        let key_for_task = request.key;
        let source_url = request.source_url;
        let target_size = request.target_size;
        let priority = request.priority;
        let animated = request.animated;
        self.spawn_task(async move {
            let cache_path = cache_dir
                .as_deref()
                .map(|directory| cache_path(directory, &key_for_task));
            let result = if animated {
                prepare_animation(
                    &client,
                    cache_path,
                    &source_url,
                    target_size,
                    &ticket,
                    download_slots,
                    decode_slots,
                    animation_decode_slots,
                    prefetch_decode_slots,
                )
                .await
            } else {
                prepare_raster(
                    &client,
                    cache_path,
                    &source_url,
                    target_size,
                    priority,
                    &ticket,
                    read_slots,
                    download_slots,
                    decode_slots,
                    animation_decode_slots,
                    prefetch_decode_slots,
                )
                .await
            };
            let result = result.map(|mut prepared| {
                if let Some(cooked) = &prepared.cooked {
                    let (tones, focus) = (cooked.tones, cooked.focus.clone());
                    let frost = cooked.frost.clone();
                    return (prepared, 0.0, tones, focus, frost);
                }
                if prepared.animation.is_none() && !prepared.warm_only {
                    trim_transparent_margins(&mut prepared.image);
                }
                let ratio = transparent_ratio(&prepared.image);
                let tones = edge_tones(&prepared.image);
                let focus: std::sync::Arc<[f32]> = column_profile(&prepared.image).into();
                let frost = frost(&prepared.image);
                (prepared, ratio, tones, focus, frost)
            });
            let _ = sender.send((source_url, target_size, animated, result));
        });
    }

    pub fn poll(&mut self, limit: usize) -> Vec<PreparedArtwork> {
        self.epoch = self.epoch.wrapping_add(1);
        while let Ok(landed) = self.receiver.try_recv() {
            self.landed.push_back(landed);
        }
        let mut ready = Vec::new();
        let mut shown = 0;
        for (source_url, target_size, animated, result) in std::mem::take(&mut self.landed) {
            let raster_key = request_key(&source_url, target_size);
            let key = if animated {
                format!("{raster_key}#animated")
            } else {
                raster_key
            };
            let prefetch = self.in_flight_prefetch.contains(&key);
            if !prefetch {
                if shown >= limit {
                    self.landed.push_back((source_url, target_size, animated, result));
                    continue;
                }
                shown += 1;
            }
            self.pending.remove(&key);
            self.in_flight.remove(&key);
            self.in_flight_prefetch.remove(&key);
            match result {
                Ok((image, transparent_ratio, tones, focus, frost)) => {
                    self.failed.remove(&key);
                    if image.warm_only {
                        continue;
                    }
                    ready.push(PreparedArtwork {
                        source_url,
                        target_size,
                        image: image.image,
                        packed: image.cooked.map(|cooked| cooked.packed),
                        animation_source: image.animation,
                        transparent_ratio,
                        tones,
                        focus,
                        frost,
                        animation_requested: animated,
                        prefetch,
                    });
                }
                Err(error) if error == crate::PASSED_OVER => {
                    if self.backdrop.as_ref().is_some_and(|(_, wanted)| *wanted == key) {
                        self.request_mode(Some(&source_url), target_size, Priority::Hero, false);
                    }
                }
                Err(error) => {
                    self.failed.insert(key, Instant::now());
                    eprintln!(
                        "[fluxa-native] artwork preparation failed for {source_url}: {error}"
                    );
                }
            }
        }
        self.start_queued();
        ready
    }

    pub(super) fn start_queued(&mut self) {
        while self.in_flight.len() < MAX_IN_FLIGHT && !self.queued.is_empty() {
            let Some(index) = next_queued_index(&self.queued) else {
                break;
            };
            if self.queued[index].priority == Priority::Prefetch
                && self.in_flight_prefetch.len() >= MAX_PREFETCH_IN_FLIGHT
            {
                break;
            }
            let request = self.queued.swap_remove(index);
            self.start_request(request);
        }
    }

    pub(super) fn can_start(&self, priority: Priority) -> bool {
        self.in_flight.len() < MAX_IN_FLIGHT
            && (priority != Priority::Prefetch
                || self.in_flight_prefetch.len() < MAX_PREFETCH_IN_FLIGHT)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn spawn_task(&self, task: impl std::future::Future<Output = ()> + Send + 'static) {
        self.runtime.spawn(task);
    }

    #[cfg(target_arch = "wasm32")]
    pub(super) fn spawn_task(&self, task: impl std::future::Future<Output = ()> + 'static) {
        wasm_bindgen_futures::spawn_local(task);
    }

    pub fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    pub fn has_foreground_pending(&self) -> bool {
        self.queued
            .iter()
            .any(|request| request.priority != Priority::Prefetch)
            || self.in_flight.len() > self.in_flight_prefetch.len()
    }

    pub fn request_is_backing_off(&self, source_url: &str, target_size: [u32; 2]) -> bool {
        let Some(source_url) = normalize_url(source_url) else {
            return false;
        };
        let key = request_key(&source_url, bounded_target(target_size));
        self.failed
            .get(&key)
            .is_some_and(|failed_at| failed_at.elapsed() < FAILED_REQUEST_RETRY_DELAY)
    }

    pub fn animated_request_is_backing_off(&self, source_url: &str, target_size: [u32; 2]) -> bool {
        let Some(source_url) = normalize_url(source_url) else {
            return false;
        };
        let key = format!(
            "{}#animated",
            request_key(&source_url, bounded_target(target_size))
        );
        self.failed
            .get(&key)
            .is_some_and(|failed_at| failed_at.elapsed() < FAILED_REQUEST_RETRY_DELAY)
    }
}

pub(super) const fn priority_rank(priority: Priority) -> u8 {
    match priority {
        Priority::Hero => 2,
        Priority::Visible => 1,
        Priority::Prefetch => 0,
    }
}

pub(super) fn next_queued_index(queued: &[QueuedArtwork]) -> Option<usize> {
    queued
        .iter()
        .enumerate()
        .max_by_key(|(_, item)| {
            (
                priority_rank(item.priority),
                item.animated,
                item.epoch,
                Reverse(item.sequence),
            )
        })
        .map(|(index, _)| index)
}
