//! CR-01: the single owner of stdout.
//!
//! One std thread writes every line. Callers hand a complete line to [`Writer::submit`] and get an acknowledgement that arrives only after
//! the line was written AND flushed (or after the write failed). Contract:
//!   * Lines are written in submission order, one `write_all` + `flush` each.
//!   * A failed or partial write makes the writer TERMINAL: that line is acknowledged with the error, and no later line is ever written.
//!     (The stream may hold a partial line; nothing may follow it.)
//!   * Queued bytes are counted and capped by `budget`. A submit that would pass the budget makes the writer terminal.
//!   * `on_dequeue` runs on the writer thread right before the write starts. It is the last point where a line can be withdrawn (a cancelled
//!     request). The request id is NOT freed there (R31-02): it stays reserved while the line is written.
//!   * `on_done` runs on the writer thread after the write is over (written and flushed, failed, or withdrawn), before the acknowledgement. The guard
//!     retires the request id there, so the reservation ends at the complete-write boundary or at the failure, even if the sending future was dropped.
//!   * `writing_since` tells a watchdog how long the current write has been running.
//!
//! Nothing here cancels an operating-system write that is blocked. The process-level watchdog bounds that case.

use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tokio::sync::oneshot;

/// Runs on the writer thread when it takes a line, before any byte of it is written. Returns false to SKIP the line (it is then acknowledged
/// as done and nothing is written). This is the last point where a line can still be withdrawn: once it returns true the write has started.
type OnDequeue = Box<dyn FnOnce() -> bool + Send>;

/// Runs on the writer thread after the write of the line is over (written and flushed, failed, or withdrawn), right before the acknowledgement.
type OnDone = Box<dyn FnOnce() + Send>;

struct Job {
    line: Vec<u8>,
    on_dequeue: Option<OnDequeue>,
    on_done: Option<OnDone>,
    ack: oneshot::Sender<io::Result<()>>,
}

struct Shared {
    budget: usize,
    queued: AtomicUsize,
    peak: AtomicUsize,
    dead: AtomicBool,
    writing_since: Mutex<Option<Instant>>,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum SubmitError {
    /// The writer is terminal (an earlier write failed, or the budget was passed).
    Terminal,
    /// This line would pass the byte budget. The writer is terminal from now on.
    OverBudget,
}

#[derive(Clone)]
pub struct Writer {
    shared: Arc<Shared>,
    tx: Sender<Job>,
}

impl Writer {
    /// Starts the writer thread. S5 (round 3.1): a thread that cannot start is an ERROR, not a silent dead writer. The caller must not serve.
    pub fn spawn<W: Write + Send + 'static>(out: W, budget: usize) -> io::Result<Writer> {
        Self::spawn_with(out, budget, |body| std::thread::Builder::new().name("atm-mcp-writer".into()).spawn(body).map(|_| ()))
    }

    /// Like [`Writer::spawn`], with an injectable thread start (tests and the failure-injection hook).
    pub fn spawn_with<W: Write + Send + 'static>(
        mut out: W,
        budget: usize,
        start: impl FnOnce(Box<dyn FnOnce() + Send + 'static>) -> io::Result<()>,
    ) -> io::Result<Writer> {
        let shared = Arc::new(Shared {
            budget,
            queued: AtomicUsize::new(0),
            peak: AtomicUsize::new(0),
            dead: AtomicBool::new(false),
            writing_since: Mutex::new(None),
        });
        let (tx, rx) = channel::<Job>();
        let worker = Arc::clone(&shared);
        start(Box::new(move || {
            while let Ok(job) = rx.recv() {
                let Job { line, on_dequeue, on_done, ack } = job;
                let len = line.len();
                let write_it = on_dequeue.is_none_or(|f| f());
                let result = if worker.dead.load(Ordering::SeqCst) {
                    Err(io::Error::new(io::ErrorKind::BrokenPipe, "atm-mcp: writer ended"))
                } else if line.is_empty() || !write_it {
                    Ok(()) // flush marker (everything before it is already written), or a line withdrawn at the dequeue point
                } else {
                    *worker.writing_since.lock().unwrap_or_else(|p| p.into_inner()) = Some(Instant::now());
                    let r = out.write_all(&line).and_then(|()| out.flush());
                    *worker.writing_since.lock().unwrap_or_else(|p| p.into_inner()) = None;
                    if r.is_err() {
                        worker.dead.store(true, Ordering::SeqCst);
                    }
                    r
                };
                worker.queued.fetch_sub(len, Ordering::SeqCst);
                if let Some(done) = on_done {
                    done();
                }
                let _ = ack.send(result);
            }
        }))?;
        Ok(Writer { shared, tx })
    }

    /// Queues one complete line (the caller includes the final `\n`). An empty `line` is a flush marker.
    pub fn submit(&self, line: Vec<u8>, on_dequeue: Option<OnDequeue>) -> Result<oneshot::Receiver<io::Result<()>>, SubmitError> {
        self.submit_with_done(line, on_dequeue, None)
    }

    /// Like [`Writer::submit`], with a callback that runs on the writer thread when the write is over (R31-02: the guard retires the request id there).
    pub fn submit_with_done(
        &self,
        line: Vec<u8>,
        on_dequeue: Option<OnDequeue>,
        on_done: Option<OnDone>,
    ) -> Result<oneshot::Receiver<io::Result<()>>, SubmitError> {
        if self.shared.dead.load(Ordering::SeqCst) {
            return Err(SubmitError::Terminal);
        }
        let len = line.len();
        let now = self.shared.queued.fetch_add(len, Ordering::SeqCst) + len;
        if now > self.shared.budget {
            self.shared.queued.fetch_sub(len, Ordering::SeqCst);
            self.shared.dead.store(true, Ordering::SeqCst);
            return Err(SubmitError::OverBudget);
        }
        self.shared.peak.fetch_max(now, Ordering::SeqCst);
        let (ack, rx) = oneshot::channel();
        if self.tx.send(Job { line, on_dequeue, on_done, ack }).is_err() {
            self.shared.queued.fetch_sub(len, Ordering::SeqCst);
            self.shared.dead.store(true, Ordering::SeqCst);
            return Err(SubmitError::Terminal);
        }
        Ok(rx)
    }

    pub fn is_terminal(&self) -> bool {
        self.shared.dead.load(Ordering::SeqCst)
    }

    /// Marks the writer terminal (the session is over). Later submits fail and queued lines are acknowledged with an error unwritten.
    pub fn terminate(&self) {
        self.shared.dead.store(true, Ordering::SeqCst);
    }

    pub fn queued_bytes(&self) -> usize {
        self.shared.queued.load(Ordering::SeqCst)
    }

    pub fn peak_queued_bytes(&self) -> usize {
        self.shared.peak.load(Ordering::SeqCst)
    }

    pub fn writing_since(&self) -> Option<Instant> {
        *self.shared.writing_since.lock().unwrap_or_else(|p| p.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    #[derive(Clone, Default)]
    struct Log(Arc<Mutex<Vec<String>>>);
    impl Log {
        fn push(&self, s: impl Into<String>) {
            self.0.lock().unwrap().push(s.into());
        }
        fn all(&self) -> Vec<String> {
            self.0.lock().unwrap().clone()
        }
    }

    struct Recording {
        log: Log,
        bytes: Arc<Mutex<Vec<u8>>>,
    }
    impl Write for Recording {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            self.log.push("write");
            self.bytes.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            self.log.push("flush");
            Ok(())
        }
    }

    fn recording() -> (Recording, Log, Arc<Mutex<Vec<u8>>>) {
        let log = Log::default();
        let bytes = Arc::new(Mutex::new(Vec::new()));
        (Recording { log: log.clone(), bytes: Arc::clone(&bytes) }, log, bytes)
    }

    /// CONTRACT: lines are written in order, each followed by a flush, and the ack arrives after the flush.
    /// S5: a writer thread that cannot start is an error that the caller sees. No writer exists that could look alive.
    #[test]
    fn a_writer_thread_that_cannot_start_is_an_error() {
        let r = Writer::spawn_with(Vec::<u8>::new(), 1024, |_body| Err(io::Error::other("no thread")));
        assert!(r.is_err());
    }

    /// CONTRACT (R31-02): `on_done` runs on the writer thread AFTER the write and the flush (and so after the dequeue hook), before the ack, for a
    /// written line and for a withdrawn line (a failed write is covered in `guard.rs`).
    #[test]
    fn on_done_runs_after_the_write_for_written_and_withdrawn_lines() {
        let (out, log, _bytes) = recording();
        let w = Writer::spawn(out, 1024).unwrap();
        let (l1, l2) = (log.clone(), log.clone());
        let a = w
            .submit_with_done(
                b"one\n".to_vec(),
                Some(Box::new({
                    let l = log.clone();
                    move || {
                        l.push("dequeue");
                        true
                    }
                })),
                Some(Box::new(move || l1.push("done"))),
            )
            .unwrap();
        let b = w.submit_with_done(b"two\n".to_vec(), Some(Box::new(|| false)), Some(Box::new(move || l2.push("done-withdrawn")))).unwrap();
        a.blocking_recv().unwrap().unwrap();
        b.blocking_recv().unwrap().unwrap();
        assert_eq!(log.all(), ["dequeue", "write", "flush", "done", "done-withdrawn"]);
    }

    #[test]
    fn lines_are_written_in_order_and_flushed_before_the_ack() {
        let (out, log, bytes) = recording();
        let w = Writer::spawn(out, 1024).unwrap();
        let a = w.submit(b"one\n".to_vec(), None).unwrap();
        let b = w.submit(b"two\n".to_vec(), None).unwrap();
        a.blocking_recv().unwrap().unwrap();
        b.blocking_recv().unwrap().unwrap();
        assert_eq!(&*bytes.lock().unwrap(), b"one\ntwo\n");
        assert_eq!(log.all(), ["write", "flush", "write", "flush"]);
        assert_eq!(w.queued_bytes(), 0);
    }

    /// CONTRACT (CR-01 id reuse): `on_dequeue` runs before the first write of its own line.
    #[test]
    fn on_dequeue_runs_before_the_write() {
        let (out, log, _) = recording();
        let w = Writer::spawn(out, 1024).unwrap();
        let l = log.clone();
        let ack = w
            .submit(
                b"x\n".to_vec(),
                Some(Box::new(move || {
                    l.push("dequeue");
                    true
                })),
            )
            .unwrap();
        ack.blocking_recv().unwrap().unwrap();
        assert_eq!(log.all(), ["dequeue", "write", "flush"]);
    }

    /// Fails after accepting `ok_bytes` bytes: a partial line is left in the stream.
    struct PartialThenFail {
        ok_bytes: usize,
        bytes: Arc<Mutex<Vec<u8>>>,
    }
    impl Write for PartialThenFail {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            let mut got = self.bytes.lock().unwrap();
            if got.len() >= self.ok_bytes {
                return Err(io::Error::new(io::ErrorKind::BrokenPipe, "pipe closed"));
            }
            let take = b.len().min(self.ok_bytes - got.len());
            got.extend_from_slice(&b[..take]);
            Ok(take)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// CONTRACT (CR-01 partial write): after one failed write nothing else reaches the stream, and later submits are refused or
    /// acknowledged with an error. The stream holds only the bytes written before the failure.
    #[test]
    fn a_partial_write_makes_the_writer_terminal_and_nothing_follows() {
        let bytes = Arc::new(Mutex::new(Vec::new()));
        let w = Writer::spawn(PartialThenFail { ok_bytes: 3, bytes: Arc::clone(&bytes) }, 1024).unwrap();
        let first = w.submit(b"hello\n".to_vec(), None).unwrap();
        let second = w.submit(b"world\n".to_vec(), None); // may already be queued behind the first
        assert!(first.blocking_recv().unwrap().is_err());
        if let Ok(rx) = second {
            assert!(rx.blocking_recv().unwrap().is_err(), "a queued line behind a failed write must not be written");
        }
        assert!(w.is_terminal());
        assert_eq!(w.submit(b"later\n".to_vec(), None).err(), Some(SubmitError::Terminal));
        assert_eq!(&*bytes.lock().unwrap(), b"hel", "bytes after the failure");
        assert_eq!(w.queued_bytes(), 0);
    }

    /// Blocks every write until the gate opens.
    struct Gated {
        gate: mpsc::Receiver<()>,
        bytes: Arc<Mutex<Vec<u8>>>,
    }
    impl Write for Gated {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            let _ = self.gate.recv_timeout(Duration::from_secs(5));
            self.bytes.lock().unwrap().extend_from_slice(b);
            Ok(b.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// CONTRACT (byte budget): with the consumer stopped, queued bytes never pass the budget; the line that would pass it is refused and
    /// the writer is terminal.
    #[test]
    fn the_byte_budget_bounds_queued_bytes_and_overflow_is_terminal() {
        let (gate_tx, gate) = mpsc::channel();
        let bytes = Arc::new(Mutex::new(Vec::new()));
        let w = Writer::spawn(Gated { gate, bytes: Arc::clone(&bytes) }, 100).unwrap();
        let mut accepted = 0usize;
        let mut refused = None;
        for _ in 0..20 {
            match w.submit(vec![b'a'; 30], None) {
                Ok(_) => accepted += 1,
                Err(e) => {
                    refused = Some(e);
                    break;
                }
            }
        }
        assert_eq!(refused, Some(SubmitError::OverBudget));
        assert_eq!(accepted, 3, "3 x 30 = 90 bytes fit in 100; the 4th does not");
        assert!(w.peak_queued_bytes() <= 100, "peak {}", w.peak_queued_bytes());
        assert!(w.is_terminal());
        for _ in 0..3 {
            let _ = gate_tx.send(());
        }
    }

    /// CONTRACT: a flush marker (empty line) is acknowledged only after every earlier line.
    #[test]
    fn a_flush_marker_completes_after_earlier_lines() {
        let (out, _, bytes) = recording();
        let w = Writer::spawn(out, 1024).unwrap();
        let _first = w.submit(b"a\n".to_vec(), None).unwrap();
        let marker = w.submit(Vec::new(), None).unwrap();
        marker.blocking_recv().unwrap().unwrap();
        assert_eq!(&*bytes.lock().unwrap(), b"a\n");
    }

    /// CONTRACT: `writing_since` is set during a blocked write and cleared afterwards (watchdog input).
    #[test]
    fn writing_since_tracks_a_blocked_write() {
        let (gate_tx, gate) = mpsc::channel();
        let bytes = Arc::new(Mutex::new(Vec::new()));
        let w = Writer::spawn(Gated { gate, bytes }, 100).unwrap();
        let ack = w.submit(b"z\n".to_vec(), None).unwrap();
        let start = Instant::now();
        while w.writing_since().is_none() && start.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(w.writing_since().is_some());
        gate_tx.send(()).unwrap();
        ack.blocking_recv().unwrap().unwrap();
        assert!(w.writing_since().is_none());
    }
}
