use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use bytes::Bytes;
use nzb_decode::decode_yenc;
use nzb_nntp::pool::PooledConnection;
use nzb_nntp::{ConnectionPool, NntpError, Pipeline, ServerConfig};
use tokio::sync::{Notify, watch};
use tokio_util::sync::CancellationToken;

use super::{NntpServer, Settings, UsenetError};

const MAX_ATTEMPTS: u32 = 4;
const MAX_REFUSALS: u32 = 30;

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

struct Idle<'a>(&'a Fetcher);

impl Drop for Idle<'_> {
    fn drop(&mut self) {
        self.0.state().idle -= 1;
    }
}

struct Job {
    id: Arc<str>,
    slot: watch::Sender<Slot>,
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
struct State {
    urgent: VecDeque<Arc<Job>>,
    ahead: VecDeque<Arc<Job>>,
    pending: HashMap<Arc<str>, Arc<Job>>,
    cache: Cache,
    idle: usize,
    fatal: Option<UsenetError>,
}

impl State {
    fn take(&mut self) -> Option<Arc<Job>> {
        while let Some(job) = self.urgent.pop_front().or_else(|| self.ahead.pop_front()) {
            if job.slot.receiver_count() == 0 {
                self.pending.remove(&job.id);
                continue;
            }
            if !job.taken.swap(true, Ordering::Relaxed) {
                return Some(job);
            }
        }
        None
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
    pool: ConnectionPool,
    pub settings: Settings,
    state: Mutex<State>,
    wake: Notify,
    closed: CancellationToken,
    downloads: AtomicUsize,
}

impl Fetcher {
    pub fn start(server: NntpServer, settings: Settings) -> Result<Arc<Self>, UsenetError> {
        let injected = |s: &str| s.contains(['\r', '\n', '\0']);
        if injected(&server.username) || injected(&server.password) {
            return Err(UsenetError::Authentication);
        }
        let config = server_config(&server, settings);
        let connections = config.connections;
        let fetcher = Arc::new(Self {
            pool: ConnectionPool::new(Arc::new(config)),
            settings,
            state: Mutex::default(),
            wake: Notify::new(),
            closed: CancellationToken::new(),
            downloads: AtomicUsize::new(0),
        });
        for _ in 0..connections {
            let worker = fetcher.clone();
            tokio::spawn(async move {
                let closed = worker.closed.clone();
                closed.run_until_cancelled(worker.run()).await;
            });
        }
        Ok(fetcher)
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn close(&self) {
        self.closed.cancel();
        let mut state = self.state();
        state.urgent.clear();
        state.ahead.clear();
        state.pending.clear();
        state.cache = Cache::default();
        state.fatal = Some(UsenetError::Connection("the stream was closed".into()));
    }

    pub fn downloads(&self) -> usize {
        self.downloads.load(Ordering::Relaxed)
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
                state.urgent.push_back(job);
                self.wake.notify_waiters();
            }
            return pending;
        }
        let (slot, receiver) = watch::channel(None);
        let job = Arc::new(Job {
            id: id.clone(),
            slot,
            taken: AtomicBool::new(false),
            urgent: AtomicBool::new(urgent),
            attempts: AtomicU32::new(0),
            refusals: AtomicU32::new(0),
        });
        state.pending.insert(id.clone(), job.clone());
        if urgent {
            state.urgent.push_back(job);
        } else {
            state.ahead.push_back(job);
        }
        self.wake.notify_waiters();
        Pending(receiver)
    }

    fn finish(&self, job: &Job, result: Result<Arc<Article>, UsenetError>) {
        let mut state = self.state();
        state.pending.remove(&job.id);
        if let Ok(article) = &result {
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
            return self.finish(&job, Err(error.clone()));
        }
        job.taken.store(false, Ordering::Relaxed);
        self.state().urgent.push_back(job);
        self.wake.notify_waiters();
    }

    fn fail_all(&self, error: UsenetError) {
        let mut state = self.state();
        state.urgent.clear();
        state.ahead.clear();
        for (_, job) in state.pending.drain() {
            job.slot.send_replace(Some(Err(error.clone())));
        }
        state.fatal = Some(error);
    }

    async fn next_job(&self) -> Arc<Job> {
        loop {
            let woken = self.wake.notified();
            tokio::pin!(woken);
            woken.as_mut().enable();
            let _idle = {
                let mut state = self.state();
                if let Some(job) = state.take() {
                    return job;
                }
                state.idle += 1;
                Idle(self)
            };
            woken.await;
        }
    }

    fn extra_job(&self) -> Option<Arc<Job>> {
        let mut state = self.state();
        if state.urgent.len() + state.ahead.len() <= state.idle {
            return None;
        }
        state.take()
    }

    async fn run(&self) {
        let mut connection: Option<PooledConnection> = None;
        loop {
            let ready = self.state().take();
            let job = match ready {
                Some(job) => job,
                None => {
                    if let Some(idle) = connection.take() {
                        self.pool.release(idle);
                    }
                    self.next_job().await
                }
            };
            let mut inflight = VecDeque::from([job]);
            if let Err(error) = self.transfer(&mut connection, &mut inflight).await {
                if let Some(broken) = connection.take() {
                    self.pool.discard(broken);
                }
                self.recover(inflight, error).await;
            }
        }
    }

    async fn transfer(
        &self,
        connection: &mut Option<PooledConnection>,
        inflight: &mut VecDeque<Arc<Job>>,
    ) -> Result<(), UsenetError> {
        let mut pooled = match connection.take() {
            Some(pooled) => pooled,
            None => self.pool.acquire().await.map_err(failure)?,
        };
        let depth = self.settings.pipeline.clamp(1, 32);
        let mut pipeline = Pipeline::new(depth as u8);
        for job in inflight.iter() {
            pipeline.submit(job.id.to_string(), 0);
        }
        while !inflight.is_empty() {
            while inflight.len() < depth {
                let Some(job) = self.extra_job() else { break };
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
                    self.pool.discard(pooled);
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
                            self.finish(&job, Ok(Arc::new(article)));
                        }
                        Err(error) => self.requeue(job, &error),
                    }
                }
                Err(NntpError::ArticleNotFound(_) | NntpError::NoArticleSelected(_)) => {
                    if let Some(job) = inflight.pop_front() {
                        let id = job.id.to_string();
                        self.finish(&job, Err(UsenetError::MissingArticle(id)));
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
            job.taken.store(false, Ordering::Relaxed);
            state.urgent.push_back(job);
        }
        self.wake.notify_waiters();
    }

    async fn recover(&self, inflight: VecDeque<Arc<Job>>, error: UsenetError) {
        if error == UsenetError::Authentication {
            return self.fail_all(error);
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
