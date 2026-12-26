use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use bytes::Bytes;
use nzb_decode::decode_yenc;
use nzb_nntp::pool::PooledConnection;
use nzb_nntp::{ConnectionPool, NntpError, Pipeline, ServerConfig};
use tokio::sync::{Notify, watch};
use tokio_util::sync::CancellationToken;

use super::{NntpServer, Settings, UsenetError};

const MAX_ATTEMPTS: u32 = 4;
const MAX_REFUSALS: u32 = 30;
const MAX_HOLES: usize = 5;
const MAX_HOLE_RUN: usize = 2;
const TYPICAL_ARTICLE: usize = 700_000;
const MAX_FAILURES: u32 = 8;
const DOWN_FOR: Duration = Duration::from_secs(30);

pub struct Article {
    pub file_size: u64,
    pub begin: u64,
    pub data: Bytes,
}

type Slot = Option<Result<Arc<Article>, UsenetError>>;

pub struct Pending(watch::Receiver<Slot>);

impl Pending {
    pub async fn article(&mut self) -> Result<Arc<Article>, UsenetError> {
        let closed = || UsenetError::Connection("the stream was closed".into());
        let slot = self
            .0
            .wait_for(Option::is_some)
            .await
            .map_err(|_| closed())?;
        slot.clone().unwrap_or_else(|| Err(closed()))
    }
}

struct Idle<'a>(&'a Fetcher, usize);

impl Drop for Idle<'_> {
    fn drop(&mut self) {
        self.0.state().queues[self.1].idle -= 1;
    }
}

struct Job {
    id: Arc<str>,
    slot: watch::Sender<Slot>,
    provider: AtomicUsize,
    taken: AtomicBool,
    urgent: AtomicBool,
    attempts: AtomicU32,
    refusals: AtomicU32,
}

#[derive(Default)]
struct Cache {
    entries: HashMap<Arc<str>, (Arc<Article>, u64)>,
    order: BTreeMap<u64, Arc<str>>,
    bytes: usize,
    clock: u64,
}

impl Cache {
    fn get(&mut self, id: &str) -> Option<Arc<Article>> {
        self.clock += 1;
        let (article, used) = self.entries.get_mut(id)?;
        if let Some(key) = self.order.remove(used) {
            self.order.insert(self.clock, key);
        }
        *used = self.clock;
        Some(article.clone())
    }

    fn insert(&mut self, id: Arc<str>, article: Arc<Article>, limit: usize) {
        let size = article.data.len();
        if size > limit || self.entries.contains_key(&id) {
            return;
        }
        while self.bytes + size > limit {
            let Some((_, oldest)) = self.order.pop_first() else {
                break;
            };
            if let Some((evicted, _)) = self.entries.remove(&oldest) {
                self.bytes -= evicted.data.len();
            }
        }
        self.clock += 1;
        self.bytes += size;
        self.order.insert(self.clock, id.clone());
        self.entries.insert(id, (article, self.clock));
    }
}

#[derive(Default)]
struct Queue {
    urgent: VecDeque<Arc<Job>>,
    ahead: VecDeque<Arc<Job>>,
    idle: usize,
    failures: u32,
    down_until: Option<Instant>,
    rejected: bool,
}

#[derive(Default)]
struct State {
    queues: Vec<Queue>,
    pending: HashMap<Arc<str>, Arc<Job>>,
    cache: Cache,
    fatal: Option<UsenetError>,
}

impl State {
    fn take(&mut self, provider: usize) -> Option<Arc<Job>> {
        let queue = self.queues.get_mut(provider)?;
        while let Some(job) = queue.urgent.pop_front().or_else(|| queue.ahead.pop_front()) {
            if job.slot.receiver_count() == 0 {
                self.pending.remove(&job.id);
                continue;
            }
            if job.provider.load(Ordering::Relaxed) == provider
                && !job.taken.swap(true, Ordering::Relaxed)
            {
                return Some(job);
            }
        }
        None
    }

    fn next_provider(&self, after: Option<usize>) -> Option<usize> {
        let now = Instant::now();
        let usable = |at: &usize| !self.queues[*at].rejected;
        let from = after.map_or(0, |at| at + 1);
        (from..self.queues.len())
            .filter(usable)
            .find(|&at| self.queues[at].down_until.is_none_or(|until| until <= now))
            .or_else(|| (from..self.queues.len()).find(usable))
    }

    fn queue(&mut self, provider: usize, job: Arc<Job>) {
        job.provider.store(provider, Ordering::Relaxed);
        job.taken.store(false, Ordering::Relaxed);
        if job.urgent.load(Ordering::Relaxed) {
            self.queues[provider].urgent.push_back(job);
        } else {
            self.queues[provider].ahead.push_back(job);
        }
    }
}

fn connection_limit(reply: &str) -> bool {
    let reply = reply.to_ascii_lowercase();
    [
        "too many connections",
        "maximum connections",
        "max connections",
        "connection limit",
        "connections limit",
        "welcome code 400",
    ]
    .iter()
    .any(|phrase| reply.contains(phrase))
}

fn failure(error: NntpError) -> UsenetError {
    match error {
        NntpError::Auth(reply)
        | NntpError::AuthRequired(reply)
        | NntpError::PermissionDenied(reply)
        | NntpError::Protocol(reply)
            if connection_limit(&reply) =>
        {
            UsenetError::TooManyConnections
        }
        NntpError::Auth(_) | NntpError::AuthRequired(_) | NntpError::PermissionDenied(_) => {
            UsenetError::Authentication
        }
        NntpError::ServiceUnavailable(_) => UsenetError::TooManyConnections,
        other => UsenetError::Connection(other.to_string()),
    }
}

fn decode(raw: &[u8]) -> Result<Article, UsenetError> {
    let bad = |why: String| UsenetError::BadArticle(why);
    let part = decode_yenc(raw).map_err(|e| bad(e.to_string()))?;
    let file_size = part.file_size.ok_or_else(|| bad("no file size".into()))?;
    let len = part.data.len() as u64;
    let begin = part.part_begin.unwrap_or(0);
    let end = part.part_end.unwrap_or(file_size);
    if len == 0 || end.checked_sub(begin) != Some(len) || end > file_size {
        return Err(bad("inconsistent part range".into()));
    }
    Ok(Article {
        file_size,
        begin,
        data: Bytes::from(part.data),
    })
}

async fn unwanted(inflight: &VecDeque<Arc<Job>>) {
    for job in inflight {
        job.slot.closed().await;
    }
}

fn server_config(server: &NntpServer, settings: Settings) -> ServerConfig {
    let login = !server.username.is_empty();
    let mut config = ServerConfig::new("usenet", &server.host);
    config.port = server.port;
    config.ssl = server.tls;
    config.username = login.then(|| server.username.clone());
    config.password = login.then(|| server.password.clone());
    config.connections = server.connections.clamp(1, 100) as u16;
    config.pipelining = settings.pipeline.clamp(1, 32) as u8;
    config.ramp_up_delay_ms = 20;
    config.trusted_fingerprint = server.trusted_fingerprint.clone();
    config.connect_timeout_secs = 15;
    config
}

pub struct Fetcher {
    pools: Vec<ConnectionPool>,
    pub settings: Settings,
    state: Mutex<State>,
    wake: Notify,
    closed: CancellationToken,
    downloads: AtomicUsize,
    failure: Mutex<Option<UsenetError>>,
    holes: Mutex<Holes>,
    article_len: AtomicUsize,
}

#[derive(Default)]
struct Holes {
    allowed: bool,
    filled: HashSet<Arc<str>>,
}

pub async fn probe(server: &NntpServer) -> Result<(), UsenetError> {
    reject_line_breaks(server)?;
    let pool = ConnectionPool::new(Arc::new(server_config(server, Settings::default())));
    let connection = pool.acquire().await.map_err(failure)?;
    pool.discard(connection);
    Ok(())
}

fn reject_line_breaks(server: &NntpServer) -> Result<(), UsenetError> {
    let injected = |s: &str| s.contains(['\r', '\n', '\0']);
    if injected(&server.username) || injected(&server.password) {
        return Err(UsenetError::Authentication);
    }
    Ok(())
}

impl Fetcher {
    pub fn start(servers: Vec<NntpServer>, settings: Settings) -> Result<Arc<Self>, UsenetError> {
        if servers.is_empty() {
            return Err(UsenetError::Connection("no provider is configured".into()));
        }
        servers.iter().try_for_each(reject_line_breaks)?;
        let configs: Vec<ServerConfig> = servers
            .iter()
            .map(|server| server_config(server, settings))
            .collect();
        let connections: Vec<u16> = configs.iter().map(|c| c.connections).collect();
        let fetcher = Arc::new(Self {
            pools: configs
                .into_iter()
                .map(|config| ConnectionPool::new(Arc::new(config)))
                .collect(),
            settings,
            state: Mutex::new(State {
                queues: servers.iter().map(|_| Queue::default()).collect(),
                ..State::default()
            }),
            wake: Notify::new(),
            closed: CancellationToken::new(),
            downloads: AtomicUsize::new(0),
            failure: Mutex::default(),
            holes: Mutex::default(),
            article_len: AtomicUsize::new(0),
        });
        for (provider, count) in connections.into_iter().enumerate() {
            for _ in 0..count {
                let worker = fetcher.clone();
                tokio::spawn(async move {
                    let closed = worker.closed.clone();
                    closed.run_until_cancelled(worker.run(provider)).await;
                });
            }
        }
        Ok(fetcher)
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn close(&self) {
        self.closed.cancel();
        let mut state = self.state();
        for queue in &mut state.queues {
            queue.urgent.clear();
            queue.ahead.clear();
        }
        state.pending.clear();
        state.cache = Cache::default();
        state.fatal = Some(UsenetError::Connection("the stream was closed".into()));
    }

    pub fn downloads(&self) -> usize {
        self.downloads.load(Ordering::Relaxed)
    }

    fn holes(&self) -> MutexGuard<'_, Holes> {
        self.holes.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn fill_holes(&self) {
        self.holes().allowed = true;
    }

    pub fn may_fill(&self, ids: &[Arc<str>], index: usize) -> bool {
        let mut holes = self.holes();
        if !holes.allowed {
            return false;
        }
        if holes.filled.contains(&ids[index]) {
            return true;
        }
        let filled = |i: &usize| ids.get(*i).is_some_and(|id| holes.filled.contains(id));
        let before = (0..index).rev().take_while(filled).count();
        let after = (index + 1..ids.len()).take_while(filled).count();
        if holes.filled.len() >= MAX_HOLES || before + after >= MAX_HOLE_RUN {
            return false;
        }
        holes.filled.insert(ids[index].clone());
        true
    }

    pub fn plant(&self, id: &Arc<str>, article: Arc<Article>) {
        let budget = self.settings.cache_bytes;
        self.state().cache.insert(id.clone(), article, budget);
    }

    pub fn article_len(&self) -> usize {
        match self.article_len.load(Ordering::Relaxed) {
            0 => TYPICAL_ARTICLE,
            len => len,
        }
    }

    pub fn record(&self, error: UsenetError) {
        let mut failure = self.failure.lock().unwrap_or_else(|e| e.into_inner());
        failure.get_or_insert(error);
    }

    pub fn failure(&self) -> Option<UsenetError> {
        self.failure
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn cached_bytes(&self) -> usize {
        self.state().cache.bytes
    }

    pub fn request(&self, id: &Arc<str>, urgent: bool) -> Pending {
        let mut state = self.state();
        if let Some(article) = state.cache.get(id) {
            return Pending(watch::channel(Some(Ok(article))).1);
        }
        if let Some(error) = &state.fatal {
            return Pending(watch::channel(Some(Err(error.clone()))).1);
        }
        if let Some(job) = state.pending.get(id).cloned() {
            let pending = Pending(job.slot.subscribe());
            if urgent
                && !job.urgent.swap(true, Ordering::Relaxed)
                && !job.taken.load(Ordering::Relaxed)
            {
                let provider = job.provider.load(Ordering::Relaxed);
                state.queues[provider].urgent.push_back(job);
                self.wake.notify_waiters();
            }
            return pending;
        }
        let (slot, receiver) = watch::channel(None);
        let job = Arc::new(Job {
            id: id.clone(),
            slot,
            provider: AtomicUsize::new(0),
            taken: AtomicBool::new(false),
            urgent: AtomicBool::new(urgent),
            attempts: AtomicU32::new(0),
            refusals: AtomicU32::new(0),
        });
        let Some(provider) = state.next_provider(None) else {
            return Pending(watch::channel(Some(Err(UsenetError::Authentication))).1);
        };
        state.pending.insert(id.clone(), job.clone());
        state.queue(provider, job);
        self.wake.notify_waiters();
        Pending(receiver)
    }

    fn finish(&self, job: &Job, result: Result<Arc<Article>, UsenetError>) {
        let mut state = self.state();
        state.pending.remove(&job.id);
        if let Ok(article) = &result {
            self.article_len
                .store(article.data.len(), Ordering::Relaxed);
            state
                .cache
                .insert(job.id.clone(), article.clone(), self.settings.cache_bytes);
        }
        job.slot.send_replace(Some(result));
    }

    fn requeue(&self, job: Arc<Job>, error: &UsenetError) {
        let exhausted = if *error == UsenetError::TooManyConnections {
            job.refusals.fetch_add(1, Ordering::Relaxed) >= MAX_REFUSALS
        } else {
            job.attempts.fetch_add(1, Ordering::Relaxed) >= MAX_ATTEMPTS - 1
        };
        if exhausted {
            return self.fail_over(job, error.clone());
        }
        let provider = job.provider.load(Ordering::Relaxed);
        self.state().queue(provider, job);
        self.wake.notify_waiters();
    }

    fn fail_over(&self, job: Arc<Job>, error: UsenetError) {
        {
            let mut state = self.state();
            let provider = job.provider.load(Ordering::Relaxed);
            if let Some(next) = state.next_provider(Some(provider)) {
                job.attempts.store(0, Ordering::Relaxed);
                job.refusals.store(0, Ordering::Relaxed);
                state.queue(next, job);
                drop(state);
                return self.wake.notify_waiters();
            }
        }
        self.finish(&job, Err(error));
    }

    fn reject(&self, provider: usize) {
        let mut state = self.state();
        state.queues[provider].rejected = true;
        let stranded: Vec<Arc<Job>> = state
            .pending
            .values()
            .filter(|job| job.provider.load(Ordering::Relaxed) == provider)
            .filter(|job| !job.taken.load(Ordering::Relaxed))
            .cloned()
            .collect();
        match state.next_provider(None) {
            Some(next) => {
                for job in stranded {
                    state.queue(next, job);
                }
            }
            None => {
                for (_, job) in state.pending.drain() {
                    job.slot
                        .send_replace(Some(Err(UsenetError::Authentication)));
                }
                state.fatal = Some(UsenetError::Authentication);
            }
        }
        drop(state);
        self.wake.notify_waiters();
    }

    async fn next_job(&self, provider: usize) -> Arc<Job> {
        loop {
            let woken = self.wake.notified();
            tokio::pin!(woken);
            woken.as_mut().enable();
            let _idle = {
                let mut state = self.state();
                if let Some(job) = state.take(provider) {
                    return job;
                }
                state.queues[provider].idle += 1;
                Idle(self, provider)
            };
            woken.await;
        }
    }

    fn extra_job(&self, provider: usize) -> Option<Arc<Job>> {
        let mut state = self.state();
        let queue = &state.queues[provider];
        if queue.urgent.len() + queue.ahead.len() <= queue.idle {
            return None;
        }
        state.take(provider)
    }

    async fn run(&self, provider: usize) {
        let mut connection: Option<PooledConnection> = None;
        loop {
            let ready = self.state().take(provider);
            let job = match ready {
                Some(job) => job,
                None => {
                    if let Some(idle) = connection.take() {
                        self.pools[provider].release(idle);
                    }
                    self.next_job(provider).await
                }
            };
            let mut inflight = VecDeque::from([job]);
            if let Err(error) = self
                .transfer(provider, &mut connection, &mut inflight)
                .await
            {
                if let Some(broken) = connection.take() {
                    self.pools[provider].discard(broken);
                }
                self.recover(provider, inflight, error).await;
            }
        }
    }

    async fn transfer(
        &self,
        provider: usize,
        connection: &mut Option<PooledConnection>,
        inflight: &mut VecDeque<Arc<Job>>,
    ) -> Result<(), UsenetError> {
        let pool = &self.pools[provider];
        let mut pooled = match connection.take() {
            Some(pooled) => pooled,
            None => pool.acquire().await.map_err(failure)?,
        };
        let depth = self.settings.pipeline.clamp(1, 32);
        let mut pipeline = Pipeline::new(depth as u8);
        for job in inflight.iter() {
            pipeline.submit(job.id.to_string(), 0);
        }
        while !inflight.is_empty() {
            while inflight.len() < depth {
                let Some(job) = self.extra_job(provider) else {
                    break;
                };
                pipeline.submit(job.id.to_string(), 0);
                inflight.push_back(job);
            }
            pipeline
                .flush_sends(&mut pooled.conn)
                .await
                .map_err(failure)?;
            let received = tokio::select! {
                received = tokio::time::timeout(
                    self.settings.stall,
                    pipeline.receive_one(&mut pooled.conn),
                ) => received
                    .map_err(|_| UsenetError::Connection("the provider stopped answering".into()))?,
                () = unwanted(inflight) => {
                    pool.discard(pooled);
                    self.put_back(inflight.drain(..));
                    return Ok(());
                }
            };
            let Some(reply) = received.map_err(failure)? else {
                return Err(UsenetError::Connection("lost a pipelined reply".into()));
            };
            match reply.result {
                Ok(response) => {
                    let Some(job) = inflight.pop_front() else {
                        break;
                    };
                    match decode(&response.data.unwrap_or_default()) {
                        Ok(article) => {
                            self.downloads.fetch_add(1, Ordering::Relaxed);
                            self.state().queues[provider].failures = 0;
                            self.finish(&job, Ok(Arc::new(article)));
                        }
                        Err(error) => self.requeue(job, &error),
                    }
                }
                Err(NntpError::ArticleNotFound(_) | NntpError::NoArticleSelected(_)) => {
                    if let Some(job) = inflight.pop_front() {
                        let id = job.id.to_string();
                        self.fail_over(job, UsenetError::MissingArticle(id));
                    }
                }
                Err(error) => return Err(failure(error)),
            }
        }
        *connection = Some(pooled);
        Ok(())
    }

    fn put_back(&self, jobs: impl Iterator<Item = Arc<Job>>) {
        let mut state = self.state();
        for job in jobs {
            let provider = job.provider.load(Ordering::Relaxed);
            state.queue(provider, job);
        }
        self.wake.notify_waiters();
    }

    async fn recover(&self, provider: usize, inflight: VecDeque<Arc<Job>>, error: UsenetError) {
        if error == UsenetError::Authentication {
            for job in &inflight {
                job.taken.store(false, Ordering::Relaxed);
            }
            return self.reject(provider);
        }
        if error != UsenetError::TooManyConnections {
            let mut state = self.state();
            let queue = &mut state.queues[provider];
            queue.failures += 1;
            if queue.failures >= MAX_FAILURES {
                queue.down_until = Some(Instant::now() + DOWN_FOR);
            }
        }
        for job in inflight {
            self.requeue(job, &error);
        }
        let pause = if error == UsenetError::TooManyConnections {
            2000
        } else {
            200
        };
        tokio::time::sleep(Duration::from_millis(pause)).await;
    }
}
