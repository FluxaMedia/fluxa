use std::cmp::Reverse;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, PoisonError};
use tokio::sync::oneshot;

#[derive(Default)]
pub(super) struct Ticket {
    rank: AtomicU8,
    seen: AtomicU64,
    sequence: AtomicU64,
    passed: AtomicBool,
}

impl Ticket {
    pub(super) fn refresh(&self, rank: u8, seen: u64, sequence: u64) {
        self.rank.fetch_max(rank, Relaxed);
        self.passed.store(false, Relaxed);
        self.seen.store(seen, Relaxed);
        self.sequence.store(sequence, Relaxed);
    }

    pub(super) fn pass_over(&self) {
        self.passed.store(true, Relaxed);
    }

    pub(super) fn wanted(&self) -> Result<(), String> {
        if self.passed.load(Relaxed) {
            Err(crate::PASSED_OVER.to_owned())
        } else {
            Ok(())
        }
    }

    pub(super) fn is_prefetch(&self) -> bool {
        self.rank.load(Relaxed) == 0
    }

    fn order(&self) -> (u8, u64, Reverse<u64>) {
        let rank = self.rank.load(Relaxed);
        let seen = self.seen.load(Relaxed);
        (rank, seen, Reverse(self.sequence.load(Relaxed)))
    }
}

struct Queue {
    free: usize,
    waiting: Vec<(Arc<Ticket>, oneshot::Sender<Permit>)>,
}

#[derive(Clone)]
pub(super) struct Gate(Arc<Mutex<Queue>>);

pub(super) struct Permit(Option<Gate>);

impl Gate {
    pub(super) fn new(slots: usize) -> Self {
        Self(Arc::new(Mutex::new(Queue {
            free: slots,
            waiting: Vec::new(),
        })))
    }

    pub(super) async fn acquire(&self, ticket: &Arc<Ticket>) -> Permit {
        let turn = {
            let mut queue = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            if queue.free > 0 {
                queue.free -= 1;
                return Permit(Some(self.clone()));
            }
            let (sender, turn) = oneshot::channel();
            queue.waiting.push((Arc::clone(ticket), sender));
            turn
        };
        turn.await.expect("artwork gate stays open")
    }

    fn release(&self) {
        loop {
            let next = {
                let mut queue = self.0.lock().unwrap_or_else(PoisonError::into_inner);
                let Some(index) = queue
                    .waiting
                    .iter()
                    .enumerate()
                    .max_by_key(|(_, (ticket, _))| ticket.order())
                    .map(|(index, _)| index)
                else {
                    queue.free += 1;
                    return;
                };
                queue.waiting.swap_remove(index).1
            };
            match next.send(Permit(Some(self.clone()))) {
                Ok(()) => return,
                Err(mut unclaimed) => unclaimed.0 = None,
            }
        }
    }
}

impl Drop for Permit {
    fn drop(&mut self) {
        if let Some(gate) = self.0.take() {
            gate.release();
        }
    }
}
