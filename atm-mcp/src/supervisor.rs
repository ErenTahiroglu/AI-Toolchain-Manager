//! CR-01: complete-process bounds.
//!
//! The runtime is a single thread, and native file reads can block a thread for an unbounded time. A timer on that runtime therefore
//! proves nothing about the whole process. The WATCHDOG is a plain OS thread that does not depend on the runtime. It ends the process when
//! one of these bounds is passed:
//!   * ADMISSION: the oldest admitted request has no written answer after `admission_deadline`.
//!   * WORKER:    a native read worker has run longer than `worker_deadline` (counted from the start of its closure).
//!   * WRITE:     one stdout write has run longer than `write_deadline + write_grace`.
//!   * SHUTDOWN:  the session ended (EOF or terminal error) and the process is still alive after `shutdown_bound`.
//!
//! HONEST LIMITS. Nothing here cancels an operating-system call. When a thread is stuck in an uninterruptible call, ending the process is
//! the only remedy, and on Windows the teardown itself can stall behind such a thread. The supervising host must therefore also be able to
//! terminate the child (the supervised process tests do exactly that, with an outer limit).

use rmcp::model::RequestId;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::writer::Writer;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bounds {
    pub admission_deadline: Duration,
    pub worker_deadline: Duration,
    pub write_deadline: Duration,
    pub write_grace: Duration,
    pub shutdown_bound: Duration,
    pub tick: Duration,
}

impl Bounds {
    /// rmcp waits at most this long for answers still being sent when its serve loop ends (rmcp 3.9.0 service.rs, drain timeout).
    pub const RMCP_DRAIN: Duration = Duration::from_secs(5);
    /// `Transport::close` of the guard is bounded by this (guard `Limits::DEFAULT.close_deadline`).
    pub const CLOSE: Duration = Duration::from_secs(2);
    pub const SHUTDOWN_SLACK: Duration = Duration::from_secs(1);

    /// The documented process-exit bound after the session ended: `RMCP_DRAIN + CLOSE + SHUTDOWN_SLACK`.
    pub const fn shutdown_formula() -> Duration {
        Duration::from_secs(Self::RMCP_DRAIN.as_secs() + Self::CLOSE.as_secs() + Self::SHUTDOWN_SLACK.as_secs())
    }

    pub const DEFAULT: Bounds = Bounds {
        admission_deadline: Duration::from_secs(20),
        worker_deadline: Duration::from_secs(30),
        write_deadline: Duration::from_secs(5),
        write_grace: Duration::from_secs(1),
        shutdown_bound: Self::shutdown_formula(),
        tick: Duration::from_millis(50),
    };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    Admission,
    Worker,
    Write,
    Shutdown,
}

/// Number of native read workers that may run at once. The runtime allows `1 (stdin) + NATIVE_PERMITS` blocking threads.
pub const NATIVE_PERMITS: usize = 2;
pub const BLOCKING_THREADS: usize = 1 + NATIVE_PERMITS;

pub struct Supervisor {
    pub bounds: Bounds,
    admitted: Mutex<HashMap<RequestId, Instant>>,
    /// Admitted requests whose client cancelled them: the answer is retired internally and NOT written (see `guard.rs`).
    cancelled: Mutex<HashSet<RequestId>>,
    /// Admitted requests whose answer is being WRITTEN right now (R31-02): the first byte may be out, so a cancel is ignored and the id stays reserved.
    writing: Mutex<HashSet<RequestId>>,
    workers: Mutex<HashMap<u64, Instant>>,
    next_worker: AtomicU64,
    ended_at: Mutex<Option<Instant>>,
    terminal: AtomicBool,
    id_violation: AtomicBool,
    writer: Mutex<Option<Writer>>,
    pub permits: Arc<tokio::sync::Semaphore>,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl Supervisor {
    pub fn new(bounds: Bounds) -> Arc<Supervisor> {
        Arc::new(Supervisor {
            bounds,
            admitted: Mutex::new(HashMap::new()),
            cancelled: Mutex::new(HashSet::new()),
            writing: Mutex::new(HashSet::new()),
            workers: Mutex::new(HashMap::new()),
            next_worker: AtomicU64::new(0),
            ended_at: Mutex::new(None),
            terminal: AtomicBool::new(false),
            id_violation: AtomicBool::new(false),
            writer: Mutex::new(None),
            permits: Arc::new(tokio::sync::Semaphore::new(NATIVE_PERMITS)),
        })
    }

    pub fn attach_writer(&self, writer: Writer) {
        *lock(&self.writer) = Some(writer);
    }

    /// False when the id is already active.
    pub fn admit(&self, id: &RequestId, now: Instant) -> bool {
        let mut map = lock(&self.admitted);
        if map.contains_key(id) {
            return false;
        }
        map.insert(id.clone(), now);
        true
    }

    pub fn is_active(&self, id: &RequestId) -> bool {
        lock(&self.admitted).contains_key(id)
    }

    pub fn release(&self, id: &RequestId) {
        self.retire(id);
    }

    /// Retires `id` and reports whether it had been cancelled. The admission, the cancel mark and the write mark change under ONE lock order
    /// (admitted, then cancelled, then writing), so a cancel can never be recorded for an id that is already retired, and a mark never outlives its
    /// admission. Retiring an id that is not admitted changes nothing and reports false.
    pub fn retire(&self, id: &RequestId) -> bool {
        let mut admitted = lock(&self.admitted);
        if admitted.remove(id).is_none() {
            return false;
        }
        let cancelled = lock(&self.cancelled).remove(id);
        lock(&self.writing).remove(id);
        cancelled
    }

    /// R31-02. The writer thread took the answer for `id` and decides now whether the line is written. False: the client cancelled before this
    /// point, the answer is withdrawn and the id is retired here. True: the write starts. The id then STAYS admitted (and charged) until
    /// [`Supervisor::retire`] runs after the complete write or the failure, and a cancel is ignored from now on. An id that is not admitted
    /// (an answer that never had an admission) is written and holds nothing.
    pub fn begin_write(&self, id: &RequestId) -> bool {
        let mut admitted = lock(&self.admitted);
        if !admitted.contains_key(id) {
            return true;
        }
        if lock(&self.cancelled).remove(id) {
            admitted.remove(id);
            return false;
        }
        lock(&self.writing).insert(id.clone());
        true
    }

    /// True while the answer of `id` is being written.
    pub fn is_writing(&self, id: &RequestId) -> bool {
        lock(&self.writing).contains(id)
    }

    /// The client cancelled `id`. Marks it only when it is admitted now and its answer is not being written yet (unknown, finished and
    /// already-writing ids are ignored). True when marked.
    pub fn cancel(&self, id: &RequestId) -> bool {
        let admitted = lock(&self.admitted);
        if admitted.contains_key(id) && !lock(&self.writing).contains(id) {
            lock(&self.cancelled).insert(id.clone());
            true
        } else {
            false
        }
    }

    pub fn admitted_count(&self) -> usize {
        lock(&self.admitted).len()
    }

    pub fn worker_started(&self, now: Instant) -> u64 {
        let n = self.next_worker.fetch_add(1, Ordering::SeqCst);
        lock(&self.workers).insert(n, now);
        n
    }

    pub fn worker_finished(&self, token: u64) {
        lock(&self.workers).remove(&token);
    }

    pub fn running_workers(&self) -> usize {
        lock(&self.workers).len()
    }

    /// The session is over (EOF, or a failed write). The shutdown clock starts at the first call.
    pub fn mark_ended(&self, now: Instant) {
        let mut at = lock(&self.ended_at);
        if at.is_none() {
            *at = Some(now);
        }
    }

    pub fn has_ended(&self) -> bool {
        lock(&self.ended_at).is_some()
    }

    /// Terminal failure (a write failed or timed out, the byte budget was passed). Implies `mark_ended`.
    pub fn mark_terminal(&self, now: Instant) {
        self.terminal.store(true, Ordering::SeqCst);
        self.mark_ended(now);
    }

    /// S1: the client reused the id of a request that it cancelled and never got an answer for. The process ends (terminal, exit code 1) and `main`
    /// writes one fixed line. Work still in flight is dropped without an answer.
    pub fn mark_id_violation(&self, now: Instant) {
        self.id_violation.store(true, Ordering::SeqCst);
        self.mark_terminal(now);
    }

    pub fn id_violation(&self) -> bool {
        self.id_violation.load(Ordering::SeqCst)
    }

    pub fn is_terminal(&self) -> bool {
        self.terminal.load(Ordering::SeqCst)
    }

    /// Pure decision: which bound, if any, is passed at `now`.
    pub fn check(&self, now: Instant) -> Option<Reason> {
        let b = &self.bounds;
        if lock(&self.admitted).values().any(|t| now.saturating_duration_since(*t) > b.admission_deadline) {
            return Some(Reason::Admission);
        }
        if lock(&self.workers).values().any(|t| now.saturating_duration_since(*t) > b.worker_deadline) {
            return Some(Reason::Worker);
        }
        if let Some(w) = lock(&self.writer).as_ref().and_then(|w| w.writing_since()) {
            if now.saturating_duration_since(w) > b.write_deadline + b.write_grace {
                return Some(Reason::Write);
            }
        }
        if let Some(t) = *lock(&self.ended_at) {
            if now.saturating_duration_since(t) > b.shutdown_bound {
                return Some(Reason::Shutdown);
            }
        }
        None
    }
}

/// Starts the watchdog thread. `on_expire` runs once, on the watchdog thread, and in production never returns (process exit).
/// R2-02: an `Err` means NO independent deadline enforcement exists. The caller must then not serve any request.
pub fn spawn_watchdog(sup: Arc<Supervisor>, on_expire: impl Fn(Reason) + Send + 'static) -> std::io::Result<()> {
    start_watchdog(sup, on_expire, |name, body| std::thread::Builder::new().name(name.into()).spawn(body).map(|_| ()))
}

/// `spawn_watchdog` with the thread start injected, so a start failure can be tested without exhausting the machine.
pub fn start_watchdog(
    sup: Arc<Supervisor>,
    on_expire: impl Fn(Reason) + Send + 'static,
    start: impl FnOnce(&str, Box<dyn FnOnce() + Send>) -> std::io::Result<()>,
) -> std::io::Result<()> {
    start(
        "atm-mcp-watchdog",
        Box::new(move || loop {
            std::thread::sleep(sup.bounds.tick);
            if let Some(reason) = sup.check(Instant::now()) {
                on_expire(reason);
                return;
            }
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn short() -> Bounds {
        Bounds {
            admission_deadline: Duration::from_secs(20),
            worker_deadline: Duration::from_secs(30),
            write_deadline: Duration::from_secs(5),
            write_grace: Duration::from_secs(1),
            shutdown_bound: Bounds::shutdown_formula(),
            tick: Duration::from_millis(5),
        }
    }

    /// CONTRACT: the documented shutdown bound is drain 5 s + close 2 s + slack 1 s = 8 s, and the default uses exactly that formula.
    #[test]
    fn shutdown_bound_is_the_documented_formula() {
        assert_eq!(Bounds::shutdown_formula(), Duration::from_secs(8));
        assert_eq!(Bounds::DEFAULT.shutdown_bound, Duration::from_secs(5 + 2 + 1));
        assert_eq!(BLOCKING_THREADS, 3);
    }

    /// CONTRACT: each bound fires only after its own limit, and names its own reason.
    #[test]
    fn each_bound_fires_after_its_limit_only() {
        let sup = Supervisor::new(short());
        let t0 = Instant::now();
        assert_eq!(sup.check(t0), None);
        assert!(sup.admit(&RequestId::Number(1), t0));
        assert_eq!(sup.check(t0 + Duration::from_secs(20)), None);
        assert_eq!(sup.check(t0 + Duration::from_secs(21)), Some(Reason::Admission));
        sup.release(&RequestId::Number(1));
        assert_eq!(sup.check(t0 + Duration::from_secs(21)), None);

        let w = sup.worker_started(t0);
        assert_eq!(sup.check(t0 + Duration::from_secs(30)), None);
        assert_eq!(sup.check(t0 + Duration::from_secs(31)), Some(Reason::Worker));
        sup.worker_finished(w);
        assert_eq!(sup.running_workers(), 0);

        sup.mark_ended(t0);
        assert_eq!(sup.check(t0 + Duration::from_secs(8)), None);
        assert_eq!(sup.check(t0 + Duration::from_secs(9)), Some(Reason::Shutdown));
    }

    /// CONTRACT (CR-01 stale release): releasing an id twice, or an id that was never admitted, changes nothing for another id.
    #[test]
    fn release_only_affects_its_own_id() {
        let sup = Supervisor::new(short());
        let now = Instant::now();
        assert!(sup.admit(&RequestId::Number(1), now));
        assert!(sup.admit(&RequestId::Number(2), now));
        sup.release(&RequestId::Number(1));
        sup.release(&RequestId::Number(1));
        sup.release(&RequestId::Number(99));
        assert!(sup.is_active(&RequestId::Number(2)));
        assert!(!sup.is_active(&RequestId::Number(1)));
        assert_eq!(sup.admitted_count(), 1);
    }

    /// CONTRACT: a duplicate active id is refused (the first request keeps its one answer).
    #[test]
    fn duplicate_active_id_is_refused() {
        let sup = Supervisor::new(short());
        let now = Instant::now();
        assert!(sup.admit(&RequestId::String("a".into()), now));
        assert!(!sup.admit(&RequestId::String("a".into()), now));
    }

    /// CONTRACT (R2-02): when the watchdog thread cannot be started, the start reports an error. The caller must then not serve.
    #[test]
    fn a_watchdog_that_cannot_start_is_reported() {
        let sup = Supervisor::new(short());
        let failing = |_name: &str, _body: Box<dyn FnOnce() + Send>| -> std::io::Result<()> {
            Err(std::io::Error::new(std::io::ErrorKind::OutOfMemory, "injected: no thread"))
        };
        assert!(start_watchdog(sup, |_| {}, failing).is_err());
    }

    /// CONTRACT: the watchdog thread calls `on_expire` once the bound passes, without any runtime.
    #[test]
    fn the_watchdog_thread_fires_without_a_runtime() {
        let mut b = short();
        b.shutdown_bound = Duration::from_millis(30);
        let sup = Supervisor::new(b);
        let (tx, rx) = std::sync::mpsc::channel();
        spawn_watchdog(Arc::clone(&sup), move |r| {
            let _ = tx.send(r);
        })
        .expect("the watchdog thread starts");
        sup.mark_terminal(Instant::now());
        assert!(sup.is_terminal());
        assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap(), Reason::Shutdown);
    }
}
