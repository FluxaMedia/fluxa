use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use bytes::Bytes;
use tokio::sync::{Notify, watch};
use tokio_rustls::rustls::ClientConfig;
use tokio_util::sync::CancellationToken;

use super::nntp::{Body, Connection, tls_config};
use super::{NntpServer, Settings, UsenetError};

const IDLE: Duration = Duration::from_secs(30);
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

pub struct Fetcher {
    server: NntpServer,
    pub settings: Settings,
    tls: Arc<ClientConfig>,
    state: Mutex<State>,
    wake: Notify,
    closed: CancellationToken,
    downloads: AtomicUsize,
}

impl Fetcher {
    pub fn start(server: NntpServer, settings: Settings) -> Result<Arc<Self>, UsenetError> {
        let injected = |s: &str| s.contains(['\r', '\n']);
        if injected(&server.username) || injected(&server.password) {
            return Err(UsenetError::Authentication);
        }
        let connections = server.connections.clamp(1, 100);
        let fetcher = Arc::new(Self {
            tls: tls_config(&server)?,
            server,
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

    fn abandon(&self, inflight: &VecDeque<Arc<Job>>) -> bool {
        if inflight.iter().any(|job| job.slot.receiver_count() > 0) {
            return false;
        }
        let mut state = self.state();
        if inflight.iter().any(|job| job.slot.receiver_count() > 0) {
            return false;
        }
        for job in inflight {
            state.pending.remove(&job.id);
        }
        true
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
        let mut connection: Option<Connection> = None;
        let mut inflight: VecDeque<Arc<Job>> = VecDeque::new();
        loop {
            if inflight.is_empty() {
                let job = match tokio::time::timeout(IDLE, self.next_job()).await {
                    Ok(job) => job,
                    Err(_) => {
                        connection = None;
                        self.next_job().await
                    }
                };
                inflight.push_back(job);
                if let Err(error) = self.start_batch(&mut connection, &mut inflight).await {
                    self.recover(&mut connection, &mut inflight, error).await;
                    continue;
                }
            }
            if let Err(error) = self.receive(&mut connection, &mut inflight).await {
                self.recover(&mut connection, &mut inflight, error).await;
            }
        }
    }

    async fn start_batch(
        &self,
        connection: &mut Option<Connection>,
        inflight: &mut VecDeque<Arc<Job>>,
    ) -> Result<(), UsenetError> {
        if connection.is_none() {
            *connection = Some(Connection::open(&self.server, self.tls.clone()).await?);
        }
        let queued = inflight.len();
        while inflight.len() < self.settings.pipeline.max(1) {
            let Some(job) = self.extra_job() else { break };
            inflight.push_back(job);
        }
        self.send(connection, inflight.range(queued - 1..)).await
    }

    async fn send(
        &self,
        connection: &mut Option<Connection>,
        jobs: impl Iterator<Item = &Arc<Job>>,
    ) -> Result<(), UsenetError> {
        let commands: String = jobs.map(|job| format!("BODY <{}>\r\n", job.id)).collect();
        match connection {
            Some(connection) if !commands.is_empty() => connection.send(&commands).await,
            _ => Ok(()),
        }
    }

    async fn receive(
        &self,
        connection: &mut Option<Connection>,
        inflight: &mut VecDeque<Arc<Job>>,
    ) -> Result<(), UsenetError> {
        let Some(open) = connection.as_mut() else {
            return Err(UsenetError::Connection("no connection".into()));
        };
        let body = open.body(|| self.abandon(inflight)).await?;
        if matches!(body, Body::Abandoned) {
            *connection = None;
            inflight.clear();
            return Ok(());
        }
        let Some(job) = inflight.pop_front() else {
            return Ok(());
        };
        match body {
            Body::Part(Ok(part)) => {
                self.downloads.fetch_add(1, Ordering::Relaxed);
                let article = Article {
                    file_size: part.file_size,
                    begin: part.begin,
                    data: Bytes::from(part.data),
                };
                self.finish(&job, Ok(Arc::new(article)));
            }
            Body::Part(Err(error)) => self.requeue(job, &error),
            Body::Missing => {
                let id = job.id.to_string();
                self.finish(&job, Err(UsenetError::MissingArticle(id)));
            }
            Body::Abandoned => {}
        }
        let queued = inflight.len();
        while inflight.len() < self.settings.pipeline.max(1) {
            let Some(job) = self.extra_job() else { break };
            inflight.push_back(job);
        }
        self.send(connection, inflight.range(queued..)).await
    }

    async fn recover(
        &self,
        connection: &mut Option<Connection>,
        inflight: &mut VecDeque<Arc<Job>>,
        error: UsenetError,
    ) {
        *connection = None;
        if error == UsenetError::Authentication {
            inflight.clear();
            return self.fail_all(error);
        }
        for job in inflight.drain(..) {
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
