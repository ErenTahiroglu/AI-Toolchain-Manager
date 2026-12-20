//! Wire guard: a thin `rmcp::transport::Transport` shim.
//!
//! WHY IT EXISTS. rmcp 3.9.0 parses each stdin line with `serde_json` straight into typed messages, where JSON objects are maps: a duplicate
//! key (envelope or inside `arguments`) is collapsed (last value wins) before any application code runs, and the SDK's own line cap defaults to
//! 16 MiB. Neither can be changed from inside a `ServerHandler`. The public `Transport` trait is the SDK's supported extension point, so this
//! shim:
//!   1. reads stdin lines itself, with a hard frame cap checked BEFORE each append (an oversized frame is dropped without being buffered);
//!   2. checks every complete frame with the SAME `serde_json` parser through a strict visitor that rejects duplicate keys at any depth and
//!      nesting deeper than `MAX_DEPTH`;
//!   3. only then lets `serde_json` build the SDK's own typed message, which the SDK dispatches (lifecycle, eras, discover and tools stay
//!      entirely in rmcp);
//!   4. sends every line through the ONE `writer::Writer` thread (same bytes as rmcp's codec: compact JSON plus `\n`).
//!
//! It does not implement JSON-RPC semantics. Rejections are answered with a fixed `-32600` error that carries the request id when the frame
//! has exactly one readable `id` and that id is neither admitted NOR parked (waiting for a slot) NOR cancelled-and-unanswered (S1); otherwise the frame is
//! dropped (the last case also ends the process). An id that is admitted or parked already has its one answer coming (R2-01). An id that was
//! ANSWERED earlier is answered again by a rejection of the new frame (one reply per frame, see the S1 text below).
//!
//! REQUEST IDENTITY (round 3.1, S1). The request-id rule is NOT the same in every supported version (checked on the public "basic" page of each):
//!   * 2025-06-18: "The request ID MUST NOT have been previously used by the requestor within the same session."
//!   * 2025-11-25: the same sentence.
//!   * 2026-07-28: "The request ID MUST NOT match the ID of any other request the sender has issued and not yet received a response for."
//!
//! So an id that was ANSWERED may be used again in 2026-07-28 and may not in the two older versions. The guard does not know which rule a client
//! follows (the version can be set per request), so it enforces only what is a violation under ALL three rules:
//!   * an id that is admitted or parked: the new frame is dropped without a reply (the first request keeps its one answer);
//!   * an id that the client CANCELLED and that never got a response on the wire (the answer is suppressed, so the client never received one): a
//!     later frame with that id, valid or malformed, is a violation. No reply is sent, nothing is admitted (a cancelled admission is never
//!     resurrected), and the process ends: one fixed stderr line, exit code 1. Work still in flight is dropped without an answer;
//!   * the ids of cancelled requests are kept in a BOUNDED set (`CancelledIds`: a keyed 64-bit hash per id, exactly `CANCELLED_IDS_MAX` entries,
//!     oldest forgotten first, allocated once). A cancelled id older than that window is no longer recognised and is served as a new request. That
//!     is a stated limit, not a guarantee. It is a tolerance limit, NOT an ownership defect: the cancel mark and the suppression belong to the
//!     ADMISSION of the id and end when it is retired, and an id that is still admitted is dropped (never admitted twice) whatever the window
//!     holds, so a forgotten id starts a new request with its own one answer;
//!   * an id that was answered is served again if a client sends it again. Under the two older versions that is a client violation that the guard
//!     does not detect; each admission still gets exactly one answer, so no reply is attributed to another request.
//!
//! Cancellation of an id that is unknown or finished is ignored and never sticks to anything.
//!
//! SESSION BOUNDS (RT-04, CR-01).
//!   5. ADMISSION: at most `Limits::max_in_flight` requests are handed to the SDK at a time. While the limit is reached, stdin is NOT read
//!      (the OS pipe applies back-pressure to the client). A request stays charged until ITS OWN answer is COMPLETELY WRITTEN (R31-02: the
//!      writer thread decides at the dequeue point whether a cancelled answer is withdrawn; after that the id stays reserved until the write is
//!      complete or has failed; a frame that reuses it meanwhile is held in the parking lot, not admitted early and not lost). There is NO time-based
//!      release: work that does not finish is bounded by the watchdog (`supervisor`), which ends the process.
//!   6. ACTIVE IDS: a request whose id is still active is dropped without an answer, and no guard reply is sent for an active id, so every
//!      admitted request gets exactly one answer.
//!   7. NOTIFICATIONS: `notifications/cancelled` is handled HERE and never forwarded (a forwarded cancel makes rmcp discard the answer, which
//!      would leave the slot charged for ever); `initialized` is forwarded once; every other notification is dropped. Cancellation has ONE
//!      decision point (R2-01): the writer thread, when it takes the answer, retires the id and learns in the same step whether the id was
//!      cancelled. A cancelled answer is then NOT written (it is acknowledged as done). A parked request that is cancelled is removed
//!      silently. A cancel that arrives after the writer took the answer is ignored: that write has started and cannot be taken back.
//!   8. WRITES: the writer thread owns stdout. `send` completes when the line is written and flushed. A failed, partial or late write
//!      makes the session terminal, and nothing is written after it. Queued bytes are capped by the writer's budget.

use crate::supervisor::Supervisor;
use crate::writer::Writer;
use rmcp::model::{ClientNotification, ClientRequest, ErrorData, JsonRpcMessage, RequestId};
use rmcp::service::{RxJsonRpcMessage, TxJsonRpcMessage};
use rmcp::transport::Transport;
use rmcp::RoleServer;
use serde::de::{DeserializeSeed, Error as _, MapAccess, SeqAccess, Visitor};
use serde::Deserialize;
use std::collections::{HashSet, VecDeque};
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};
use tokio::sync::Notify;

/// Largest accepted frame (one JSON-RPC line), in bytes. Tool arguments are separately limited to 1 KiB.
pub const MAX_FRAME_BYTES: usize = 16 * 1024;
/// Deepest accepted JSON nesting (serde_json's own limit is 128).
pub const MAX_DEPTH: usize = 32;

/// Session bounds (see the module text).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub max_in_flight: usize,
    pub write_deadline: Duration,
    pub close_deadline: Duration,
}

impl Limits {
    /// Production values. A tool answer takes milliseconds; 8 parallel requests are far more than a host needs.
    pub const DEFAULT: Limits = Limits { max_in_flight: 8, write_deadline: Duration::from_secs(5), close_deadline: Duration::from_secs(2) };
}

/// Byte budget of the writer queue: 8 admitted answers at the largest reviewed complete-line bound (search, 65,836 bytes) plus slack for
/// guard rejection replies (they are awaited one at a time, so at most one is queued).
/// Requests that wait for a free slot while the table is full. The guard keeps reading while they wait (so cancellations and EOF stay
/// visible) and stops at this number; with `MAX_FRAME_BYTES` this bounds the waiting memory at 128 KiB.
pub const PARK_MAX: usize = 8;

pub const WRITER_BUDGET: usize = 8 * 65_836 + 16 * 1024;

/// How many cancelled request ids the guard remembers (S1). A fixed count: both containers are allocated once and never grow.
pub const CANCELLED_IDS_MAX: usize = 1024;

/// Bounded memory of the ids of requests that were cancelled and got no wire response. The ids are kept as a per-process keyed 64-bit hash:
/// the key is random, so a client cannot choose two ids that collide, and a long id costs the same as a short one.
struct CancelledIds {
    hasher: std::collections::hash_map::RandomState,
    set: HashSet<u64>,
    order: VecDeque<u64>,
    cap: usize,
}

impl CancelledIds {
    fn new(cap: usize) -> Self {
        // One spare slot: an insert pushes first and then drops the oldest, so neither container ever has to grow.
        Self { hasher: Default::default(), set: HashSet::with_capacity(cap + 1), order: VecDeque::with_capacity(cap + 1), cap }
    }
    fn key(&self, id: &RequestId) -> u64 {
        use std::hash::BuildHasher;
        self.hasher.hash_one(id)
    }
    fn contains(&self, id: &RequestId) -> bool {
        self.set.contains(&self.key(id))
    }
    /// Remembers the id; the oldest entry leaves when the cap is passed.
    fn insert(&mut self, id: &RequestId) {
        let k = self.key(id);
        if !self.set.insert(k) {
            return;
        }
        self.order.push_back(k);
        while self.order.len() > self.cap {
            if let Some(old) = self.order.pop_front() {
                self.set.remove(&old);
            }
        }
    }
}

/// Shared between `receive` and the `'static` send futures.
struct Session {
    limits: Limits,
    sup: Arc<Supervisor>,
    writer: Writer,
    freed: Notify,
    dead: AtomicBool,
}

impl Session {
    fn full(&self) -> bool {
        self.sup.admitted_count() >= self.limits.max_in_flight
    }

    fn release(&self, id: &RequestId) {
        self.sup.release(id);
        self.freed.notify_one();
    }

    /// The writer took the answer for `id`: say whether the answer may be written. False when the client cancelled `id` before this point
    /// (R2-01): the answer is then withdrawn, nothing goes on the wire, and the id is retired here, once. True: the write starts and the id STAYS
    /// reserved (R31-02) until `finish_write` runs after the complete write or the failure.
    fn begin_write(&self, id: &RequestId) -> bool {
        let write = self.sup.begin_write(id);
        if !write {
            self.freed.notify_one();
        }
        write
    }

    /// The write of the answer for `id` is over (complete, or failed): retire the id and free its slot.
    fn finish_write(&self, id: &RequestId) {
        self.sup.retire(id);
        self.freed.notify_one();
    }

    /// The session is over and nothing more is written.
    fn fail(&self) {
        self.dead.store(true, Ordering::SeqCst);
        self.writer.terminate();
        self.sup.mark_terminal(Instant::now());
        self.freed.notify_one();
    }

    fn is_dead(&self) -> bool {
        self.dead.load(Ordering::SeqCst)
    }
}

/// Frees an admitted id unless the line was queued (then the writer's two callbacks own it: the dequeue hook decides, the end of the write retires). It also covers a send future that is
/// dropped before its first poll, and every early return before the queue.
struct ReleaseGuard {
    session: Arc<Session>,
    id: Option<RequestId>,
}

impl ReleaseGuard {
    /// The line was queued: the writer's dequeue hook now owns the release.
    fn disarm(&mut self) {
        self.id = None;
    }
}

impl Drop for ReleaseGuard {
    fn drop(&mut self) {
        if let Some(id) = self.id.take() {
            self.session.release(&id);
        }
    }
}

/// The id a server message answers, if it is a response or an error with an id.
fn answered_id(item: &TxJsonRpcMessage<RoleServer>) -> Option<RequestId> {
    match item {
        JsonRpcMessage::Response(r) => Some(r.id.clone()),
        JsonRpcMessage::Error(e) => e.id.clone(),
        _ => None,
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Reject {
    NotJson,
    DuplicateKey,
    TooDeep,
}

struct Strict {
    depth: usize,
}

impl<'de> DeserializeSeed<'de> for Strict {
    type Value = ();
    fn deserialize<D: serde::Deserializer<'de>>(self, d: D) -> Result<(), D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Strict {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("json")
    }
    fn visit_bool<E>(self, _: bool) -> Result<(), E> {
        Ok(())
    }
    fn visit_i64<E>(self, _: i64) -> Result<(), E> {
        Ok(())
    }
    fn visit_u64<E>(self, _: u64) -> Result<(), E> {
        Ok(())
    }
    fn visit_f64<E>(self, _: f64) -> Result<(), E> {
        Ok(())
    }
    fn visit_str<E>(self, _: &str) -> Result<(), E> {
        Ok(())
    }
    fn visit_unit<E>(self) -> Result<(), E> {
        Ok(())
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<(), A::Error> {
        if self.depth >= MAX_DEPTH {
            return Err(A::Error::custom("ATM_TOO_DEEP"));
        }
        while a.next_element_seed(Strict { depth: self.depth + 1 })?.is_some() {}
        Ok(())
    }
    fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<(), A::Error> {
        if self.depth >= MAX_DEPTH {
            return Err(A::Error::custom("ATM_TOO_DEEP"));
        }
        let mut seen: HashSet<String> = HashSet::new();
        // Keys are compared AFTER JSON unescaping, so "a" and "a" are the same key.
        while let Some(key) = a.next_key::<String>()? {
            if !seen.insert(key) {
                return Err(A::Error::custom("ATM_DUPLICATE_KEY"));
            }
            a.next_value_seed(Strict { depth: self.depth + 1 })?;
        }
        Ok(())
    }
}

/// Strict structural check of one frame (no trailing bytes after the single JSON value).
pub fn check_frame(frame: &[u8]) -> Result<(), Reject> {
    let mut de = serde_json::Deserializer::from_slice(frame);
    let result = Strict { depth: 0 }.deserialize(&mut de).and_then(|()| de.end());
    match result {
        Ok(()) => Ok(()),
        Err(e) => {
            let msg = e.to_string();
            if msg.contains("ATM_DUPLICATE_KEY") {
                Err(Reject::DuplicateKey)
            } else if msg.contains("ATM_TOO_DEEP") || msg.contains("recursion limit") {
                Err(Reject::TooDeep)
            } else {
                Err(Reject::NotJson)
            }
        }
    }
}

#[derive(Deserialize)]
struct IdOnly {
    #[serde(default)]
    id: Option<RequestId>,
}

/// The request id of a frame, only when the frame is an object with at most one `id` key that is a string or an integer.
fn readable_id(frame: &[u8]) -> Option<RequestId> {
    // Serde reads a one-element JSON array as a one-field struct, so `[1]` would give an id. Require an object root first.
    let first = frame.iter().find(|b| !matches!(**b, b' ' | b'\t' | b'\r' | b'\n'))?;
    if *first != b'{' {
        return None;
    }
    serde_json::from_slice::<IdOnly>(frame).ok().and_then(|v| v.id)
}

const UTF8_BOM: &[u8] = b"\xEF\xBB\xBF";

fn trim_frame(raw: &[u8]) -> &[u8] {
    let line = raw.strip_suffix(b"\n").unwrap_or(raw);
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    line.strip_prefix(UTF8_BOM).unwrap_or(line)
}

/// A reply send that has been started. It is kept in the struct, never dropped half-way, so a cancelled `receive` resumes it instead of
/// re-encoding the reply (which would put two copies of one error reply on stdout).
type SendFuture = std::pin::Pin<Box<dyn std::future::Future<Output = std::io::Result<()>> + Send>>;

pub struct GuardedTransport<R: AsyncRead> {
    read: BufReader<R>,
    line: Vec<u8>,
    discarding: bool,
    pending: VecDeque<TxJsonRpcMessage<RoleServer>>,
    /// Requests read while the table was full, in arrival order.
    parked: VecDeque<RxJsonRpcMessage<RoleServer>>,
    initialized_forwarded: bool,
    /// Id of the `initialize` request: MCP forbids cancelling it, so a cancel naming it is ignored. It is set when the request is READ (before it
    /// may wait for a slot), so a cancel that names a parked `initialize` is ignored too (S2). A client that reuses it after a cancel is a violation (CancelledIds), so it needs no reset.
    init_id: Option<RequestId>,
    /// The ids of requests that this session cancelled and never answered (bounded, S1).
    cancelled_ids: CancelledIds,
    inflight: Option<SendFuture>,
    session: Arc<Session>,
}

fn io_err(kind: std::io::ErrorKind, text: &'static str) -> std::io::Error {
    std::io::Error::new(kind, text)
}

impl<R> GuardedTransport<R>
where
    R: AsyncRead + Unpin + Send,
{
    /// Production wiring: the supervisor and the writer are created by `main` (the watchdog needs the same supervisor).
    pub fn new(read: R, writer: Writer, sup: Arc<Supervisor>) -> Self {
        Self::with_limits(read, writer, sup, Limits::DEFAULT)
    }

    /// Tests use short limits; production uses [`Limits::DEFAULT`] through [`GuardedTransport::new`].
    pub fn with_limits(read: R, writer: Writer, sup: Arc<Supervisor>, limits: Limits) -> Self {
        sup.attach_writer(writer.clone());
        Self {
            read: BufReader::new(read),
            line: Vec::new(),
            discarding: false,
            pending: VecDeque::new(),
            parked: VecDeque::new(),
            initialized_forwarded: false,
            init_id: None,
            cancelled_ids: CancelledIds::new(CANCELLED_IDS_MAX),
            inflight: None,
            session: Arc::new(Session { limits, sup, writer, freed: Notify::new(), dead: AtomicBool::new(false) }),
        }
    }

    /// One line through the writer thread. `release` retires the id of the answered request, and ONLY through the writer's two callbacks
    /// (the dequeue hook decides whether the line is written; the end of the write retires the id, exactly once), or directly when the line was never queued (including a future that is dropped
    /// before its first poll: `ReleaseGuard`). Rejection replies never release.
    ///
    /// The write deadline counts from the START of the write, as published by the writer thread (`Writer::writing_since`), never from the
    /// moment the line was queued: a host that reads steadily but slowly must not lose the session because lines wait in the queue.
    fn send_line(
        &self,
        item: TxJsonRpcMessage<RoleServer>,
        release: bool,
    ) -> impl std::future::Future<Output = std::io::Result<()>> + Send + 'static {
        let session = Arc::clone(&self.session);
        let id = if release { answered_id(&item) } else { None };
        let encoded = serde_json::to_vec(&item).map(|mut v| {
            v.push(b'\n');
            v
        });
        let mut guard = ReleaseGuard { session: Arc::clone(&session), id: id.clone() };
        async move {
            if session.is_dead() {
                return Err(io_err(std::io::ErrorKind::BrokenPipe, "atm-mcp: session ended"));
            }
            let line = match encoded {
                Ok(line) => line,
                Err(_) => {
                    session.fail();
                    return Err(io_err(std::io::ErrorKind::InvalidData, "atm-mcp: answer not encodable"));
                }
            };
            // The cancellation decision is made by the writer thread when it takes the line (`retire_for_write`): that is the last point
            // before the first byte, so a cancel that arrives while the answer waits in the queue still withdraws it.
            // R31-02: the id stays reserved while the line is written. `wrote` tells the completion callback whether THIS line started a write, so a
            // withdrawn (cancelled) line never retires an admission that a later request may already hold.
            let wrote = Arc::new(AtomicBool::new(false));
            let hook: Option<Box<dyn FnOnce() -> bool + Send>> = id.clone().map(|id| {
                let s = Arc::clone(&session);
                let wrote = Arc::clone(&wrote);
                Box::new(move || {
                    let write = s.begin_write(&id);
                    // only a line that really started a write (the id was admitted and is now marked) may retire the id later
                    wrote.store(write && s.sup.is_writing(&id), Ordering::SeqCst);
                    write
                }) as Box<dyn FnOnce() -> bool + Send>
            });
            let done: Option<Box<dyn FnOnce() + Send>> = id.clone().map(|id| {
                let s = Arc::clone(&session);
                Box::new(move || {
                    if wrote.load(Ordering::SeqCst) {
                        s.finish_write(&id);
                    }
                }) as Box<dyn FnOnce() + Send>
            });
            let mut ack = match session.writer.submit_with_done(line, hook, done) {
                Ok(ack) => ack,
                Err(_) => {
                    session.fail();
                    return Err(io_err(std::io::ErrorKind::BrokenPipe, "atm-mcp: writer ended"));
                }
            };
            // Queued: from here the writer's two callbacks own the reservation (dequeue decides, the end of the write retires).
            guard.disarm();
            loop {
                match tokio::time::timeout(Duration::from_millis(50), &mut ack).await {
                    Ok(Ok(Ok(()))) => return Ok(()),
                    Ok(Ok(Err(e))) => {
                        session.fail();
                        return Err(e);
                    }
                    Ok(Err(_)) => {
                        session.fail();
                        return Err(io_err(std::io::ErrorKind::BrokenPipe, "atm-mcp: writer ended"));
                    }
                    Err(_) => {
                        if session.writer.writing_since().is_some_and(|t| t.elapsed() > session.limits.write_deadline) {
                            session.fail();
                            return Err(io_err(std::io::ErrorKind::TimedOut, "atm-mcp: stdout write deadline passed"));
                        }
                    }
                }
            }
        }
    }

    /// Reads one `\n`-terminated frame into `self.line`, checking the cap before every append. Cancel-safe: `fill_buf` consumes nothing
    /// when dropped, and partial bytes stay in `self.line`. Returns `Ok(true)` for a complete frame, `Ok(false)` at EOF.
    async fn read_frame(&mut self) -> std::io::Result<Option<bool>> {
        loop {
            let available = self.read.fill_buf().await?;
            if available.is_empty() {
                return Ok(Some(false));
            }
            let newline = available.iter().position(|b| *b == b'\n');
            let take = newline.map_or(available.len(), |i| i + 1);
            if self.discarding {
                self.read.consume(take);
                if newline.is_some() {
                    self.discarding = false;
                }
                continue;
            }
            if self.line.len().saturating_add(take) > MAX_FRAME_BYTES {
                // Oversized: nothing of it is kept; skip to the end of the line.
                self.line.clear();
                self.read.consume(take);
                self.discarding = newline.is_none();
                return Ok(None);
            }
            self.line.extend_from_slice(&available[..take]);
            self.read.consume(take);
            if newline.is_some() {
                return Ok(Some(true));
            }
        }
    }

    /// Queues a guard rejection reply, unless the id is active (that id already has its one answer coming).
    fn note_initialize(&mut self, request: &rmcp::model::JsonRpcRequest<ClientRequest>) {
        if matches!(request.request, ClientRequest::InitializeRequest(_)) {
            self.init_id = Some(request.id.clone());
        }
    }

    /// Answers a rejected frame when it is safe. Returns `true` when the frame reuses the id of a request that was cancelled and never answered (a
    /// violation under every supported version, S1): then nothing is queued and the caller ends the session.
    fn reject(&mut self, frame: &[u8]) -> bool {
        if let Some(id) = readable_id(frame) {
            let parked = self.parked.iter().any(|m| matches!(m, JsonRpcMessage::Request(r) if r.id == id));
            if parked || self.session.sup.is_active(&id) {
                return false; // that id has its one answer coming
            }
            if self.cancelled_ids.contains(&id) {
                return true;
            }
            self.pending.push_back(TxJsonRpcMessage::<RoleServer>::error(ErrorData::invalid_request("Invalid request", None), Some(id)));
        }
        false
    }

    /// The client reused the id of a cancelled request. The process ends with one fixed line and exit code 1 (see the module text).
    fn violation(&mut self) -> Option<RxJsonRpcMessage<RoleServer>> {
        self.session.sup.mark_id_violation(Instant::now());
        None
    }
}

impl<R> Transport<RoleServer> for GuardedTransport<R>
where
    R: AsyncRead + Unpin + Send,
{
    type Error = std::io::Error;

    fn send(&mut self, item: TxJsonRpcMessage<RoleServer>) -> impl std::future::Future<Output = Result<(), Self::Error>> + Send + 'static {
        self.send_line(item, true)
    }

    async fn receive(&mut self) -> Option<RxJsonRpcMessage<RoleServer>> {
        loop {
            // A failed write ends the session.
            if self.session.is_dead() {
                self.session.sup.mark_ended(Instant::now());
                return None;
            }
            // Rejection replies first. A reply is popped ONCE, turned into a send future that lives in `self.inflight`, and driven to
            // completion here. If `receive` is cancelled while that future is pending, the future stays stored and the next call resumes it.
            if self.inflight.is_none() {
                if let Some(reply) = self.pending.pop_front() {
                    self.inflight = Some(Box::pin(self.send_line(reply, false)));
                }
            }
            if let Some(fut) = self.inflight.as_mut() {
                let sent = fut.await;
                self.inflight = None;
                if sent.is_err() {
                    self.session.sup.mark_ended(Instant::now());
                    return None;
                }
                continue;
            }
            // Parked requests are admitted first, in arrival order, as slots free up.
            let front_waits_for_a_write =
                matches!(self.parked.front(), Some(JsonRpcMessage::Request(r)) if self.session.sup.is_writing(&r.id));
            if !self.session.full() && !front_waits_for_a_write {
                if let Some(parked) = self.parked.pop_front() {
                    if let JsonRpcMessage::Request(request) = parked {
                        if self.session.sup.admit(&request.id, Instant::now()) {
                            self.note_initialize(&request);
                            return Some(JsonRpcMessage::Request(request));
                        }
                    }
                    continue;
                }
            }
            // The parking lot is full: stdin is not consumed (the pipe pushes back on the client), but it is watched for EOF without
            // consuming anything (cancel-safe). The short wait only avoids a spin; it never frees a slot.
            if self.parked.len() >= PARK_MAX {
                let session = Arc::clone(&self.session);
                tokio::select! {
                    _ = session.freed.notified() => {}
                    peeked = self.read.fill_buf() => {
                        let eof = peeked.map_or(true, |b| b.is_empty());
                        if eof {
                            self.session.sup.mark_ended(Instant::now());
                            return None;
                        }
                        let _ = tokio::time::timeout(Duration::from_millis(50), session.freed.notified()).await;
                    }
                }
                continue;
            }
            // R31-02 (EGM): a parked request may wait for a write or a free slot. Then the wait must also end when a slot is freed, not only
            // when stdin has a new line, or the parked request would stay unanswered. `read_frame` is cancel-safe (see its text); the permit
            // that `notify_one` stores covers a free that lands between the check above and this wait.
            let read = if self.parked.is_empty() {
                self.read_frame().await
            } else {
                let session = Arc::clone(&self.session);
                tokio::select! {
                    _ = session.freed.notified() => continue,
                    r = self.read_frame() => r,
                }
            };
            match read {
                Err(_) | Ok(Some(false)) => {
                    self.session.sup.mark_ended(Instant::now());
                    return None;
                }
                Ok(None) => continue, // oversized frame dropped
                Ok(Some(true)) => {}
            }
            let frame = trim_frame(&self.line).to_vec();
            self.line.clear();
            if frame.is_empty() {
                continue;
            }
            if let Err(_reason) = check_frame(&frame) {
                if self.reject(&frame) {
                    return self.violation();
                }
                continue;
            }
            match serde_json::from_slice::<RxJsonRpcMessage<RoleServer>>(&frame) {
                // A JSON-RPC response or error from the client answers nothing (this server sends no requests): dropped.
                Ok(JsonRpcMessage::Response(_)) | Ok(JsonRpcMessage::Error(_)) => continue,
                // Client notifications (module text, point 7): cancellation is honored here, `initialized` is forwarded once, the rest is dropped.
                Ok(JsonRpcMessage::Notification(n)) => match &n.notification {
                    ClientNotification::CancelledNotification(c) => {
                        if let Some(id) = c.params.request_id.clone().filter(|id| self.init_id.as_ref() != Some(id)) {
                            let before = self.parked.len();
                            self.parked.retain(|m| !matches!(m, JsonRpcMessage::Request(r) if r.id == id));
                            if self.parked.len() != before {
                                self.cancelled_ids.insert(&id); // removed while waiting: it will never be answered
                            } else if self.session.sup.cancel(&id) {
                                // Admitted: its answer is suppressed, so the client never gets a response (unknown and finished ids are ignored).
                                self.cancelled_ids.insert(&id);
                            }
                        }
                        continue;
                    }
                    ClientNotification::InitializedNotification(_) if !self.initialized_forwarded => {
                        self.initialized_forwarded = true;
                        return Some(JsonRpcMessage::Notification(n));
                    }
                    _ => continue,
                },
                // A request with an id that is still active or waiting is dropped; the first request keeps its one answer.
                Ok(JsonRpcMessage::Request(request)) => {
                    let waiting = self.parked.iter().any(|m| matches!(m, JsonRpcMessage::Request(r) if r.id == request.id));
                    if waiting {
                        continue;
                    }
                    // R31-02: the answer of that id is being written right now. The id is still reserved, so the request is NOT admitted yet and the
                    // frame is not lost: it waits in the parking lot and is admitted when the write is over (a client that has read a whole answer
                    // may legally send the id again under 2026-07-28).
                    if self.session.sup.is_writing(&request.id) {
                        self.parked.push_back(JsonRpcMessage::Request(request));
                        continue;
                    }
                    if self.session.sup.is_active(&request.id) {
                        continue;
                    }
                    // S1: the id of a cancelled request that never got a response. No reply, no admission, and the process ends.
                    if self.cancelled_ids.contains(&request.id) {
                        return self.violation();
                    }
                    self.note_initialize(&request); // S2: before it may wait for a slot
                    if self.session.full() {
                        self.parked.push_back(JsonRpcMessage::Request(request));
                        continue;
                    }
                    if self.session.sup.admit(&request.id, Instant::now()) {
                        return Some(JsonRpcMessage::Request(request));
                    }
                    continue;
                }
                Err(_) => {
                    if self.reject(&frame) {
                        return self.violation();
                    }
                }
            }
        }
    }

    /// Bounded: waits until everything queued is written, at most `close_deadline`.
    async fn close(&mut self) -> Result<(), Self::Error> {
        let marker = match self.session.writer.submit(Vec::new(), None) {
            Ok(rx) => rx,
            Err(_) => return Err(io_err(std::io::ErrorKind::BrokenPipe, "atm-mcp: writer ended")),
        };
        match tokio::time::timeout(self.session.limits.close_deadline, marker).await {
            Ok(Ok(result)) => result,
            _ => Err(io_err(std::io::ErrorKind::TimedOut, "atm-mcp: close deadline passed")),
        }
    }
}

#[cfg(test)]
mod tests {
    //! Each test states the pass/reject contract it covers.
    use super::*;
    use std::io::{self, Write};
    use std::sync::Mutex;
    use tokio::io::AsyncWriteExt;

    /// One JSON escape sequence for one character, built at run time: the fixture really contains a backslash, `u` and four hex digits.
    fn esc(c: char) -> String {
        format!("{}u{:04x}", char::from(92u8), c as u32)
    }

    // ---- check_frame: duplicate-key contract ---------------------------------------------------------------------------------------------

    /// CONTRACT: two textually identical keys in one object are a duplicate, at the root, inside nested objects and inside arrays.
    #[test]
    fn plain_duplicate_keys_are_rejected_at_every_depth() {
        assert_eq!(check_frame(br#"{"a":1,"a":2}"#), Err(Reject::DuplicateKey));
        assert_eq!(check_frame(br#"{"p":{"arguments":{"id":"x","id":"y"}}}"#), Err(Reject::DuplicateKey));
        assert_eq!(check_frame(br#"{"p":[{"k":1,"k":1}]}"#), Err(Reject::DuplicateKey));
    }

    /// CONTRACT: keys are compared AFTER JSON unescaping. The fixtures are raw JSON text that spells one key with an escape sequence, so
    /// they differ from the plain fixtures above at the byte level (asserted) but are the same key once decoded.
    #[test]
    fn escaped_duplicate_keys_are_rejected_after_unescaping() {
        let ascii = format!("{{\"a\":1,\"{}\":2}}", esc('a'));
        assert!(ascii.contains("u0061"), "fixture must contain a real escape sequence");
        assert_ne!(ascii, r#"{"a":1,"a":2}"#);
        assert_eq!(check_frame(ascii.as_bytes()), Err(Reject::DuplicateKey));
        let nested = format!("{{\"params\":{{\"arguments\":{{\"id\":1,\"{}d\":2}}}}}}", esc('i'));
        assert!(nested.contains("u0069d"));
        assert_eq!(check_frame(nested.as_bytes()), Err(Reject::DuplicateKey));
        let meta = format!("{{\"params\":{{\"_meta\":{{}},\"{}meta\":{{}}}}}}", esc('_'));
        assert!(meta.contains("u005fmeta"));
        assert_eq!(check_frame(meta.as_bytes()), Err(Reject::DuplicateKey));
        let non_ascii = format!("{{\"\u{e9}\":1,\"{}\":2}}", esc('\u{e9}'));
        assert!(non_ascii.contains("u00e9"));
        assert_eq!(check_frame(non_ascii.as_bytes()), Err(Reject::DuplicateKey));
    }

    /// CONTRACT (the PASS side): different keys never collide, an escape that decodes to a DIFFERENT key is not a duplicate, and one key
    /// spelled with an escape is still a single key.
    #[test]
    fn distinct_and_single_escaped_keys_pass() {
        assert_eq!(check_frame(br#"{"a":1,"b":{"a":2}}"#), Ok(()));
        let other = format!("{{\"a\":1,\"{}\":2}}", esc('b'));
        assert_eq!(check_frame(other.as_bytes()), Ok(()));
        let single = format!("{{\"{}\":1}}", esc('a'));
        assert_eq!(check_frame(single.as_bytes()), Ok(()));
        assert_eq!(check_frame(br#"{"a":[{"a":1},{"a":2}]}"#), Ok(()));
    }

    /// CONTRACT: nesting deeper than MAX_DEPTH is refused, exactly MAX_DEPTH passes, absurd depth does not crash, garbage is NotJson.
    #[test]
    fn depth_and_garbage_are_rejected() {
        let deep = format!("{}1{}", "[".repeat(MAX_DEPTH + 1), "]".repeat(MAX_DEPTH + 1));
        assert_eq!(check_frame(deep.as_bytes()), Err(Reject::TooDeep));
        let ok = format!("{}1{}", "[".repeat(MAX_DEPTH), "]".repeat(MAX_DEPTH));
        assert_eq!(check_frame(ok.as_bytes()), Ok(()));
        let very_deep = format!("{}1{}", "[".repeat(5000), "]".repeat(5000));
        assert!(check_frame(very_deep.as_bytes()).is_err());
        assert_eq!(check_frame(b"{"), Err(Reject::NotJson));
        assert_eq!(check_frame(br#"{"a":1} {"b":2}"#), Err(Reject::NotJson));
        assert_eq!(check_frame(b"\xff\xfe"), Err(Reject::NotJson));
    }

    /// CONTRACT: a rejected frame is answered only when its request id is unambiguous. A duplicated id, including one spelled with an
    /// escape, a null id, a missing id and a non-object give no id (no reply).
    #[test]
    fn id_is_read_only_when_unambiguous() {
        assert!(readable_id(br#"{"id":7,"method":"x"}"#).is_some());
        assert!(readable_id(br#"{"id":"a","id":"b"}"#).is_none());
        let escaped_dup = format!("{{\"id\":1,\"{}d\":2}}", esc('i'));
        assert!(readable_id(escaped_dup.as_bytes()).is_none());
        assert!(readable_id(br#"{"id":null}"#).is_none());
        assert!(readable_id(br#"{"method":"x"}"#).is_none());
        assert!(readable_id(b"[1]").is_none());
        assert!(readable_id(br#"{"id":7}"#).is_some());
        assert!(readable_id(b"  \t\r\n{\"id\":7}").is_some());
        assert!(readable_id(br#"["id"]"#).is_none());
        assert!(readable_id(b"null").is_none());
        assert!(readable_id(b"123").is_none());
        assert!(readable_id(b"").is_none());
    }

    // ---- transport: reply queue, cancellation, short writes, EOF -----------------------------------------------------------------------

    type Bytes = Arc<Mutex<Vec<u8>>>;

    /// Accepts at most 3 bytes per `write` call (short writes); `write_all` must loop.
    struct Throttled(Bytes);
    impl Write for Throttled {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            let n = data.len().min(3);
            self.0.lock().unwrap().extend_from_slice(&data[..n]);
            Ok(n)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// Never accepts a byte within the test (a client that does not read stdout).
    struct Stuck;
    impl Write for Stuck {
        fn write(&mut self, _data: &[u8]) -> io::Result<usize> {
            std::thread::sleep(Duration::from_secs(20));
            Err(io::Error::new(io::ErrorKind::BrokenPipe, "stuck"))
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// Accepts `ok` bytes, then fails every write (a partial line stays in the stream).
    struct PartialThenFail {
        ok: usize,
        bytes: Bytes,
    }
    impl Write for PartialThenFail {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            let mut got = self.bytes.lock().unwrap();
            if got.len() >= self.ok {
                return Err(io::Error::new(io::ErrorKind::BrokenPipe, "closed"));
            }
            let take = data.len().min(self.ok - got.len());
            got.extend_from_slice(&data[..take]);
            Ok(take)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// Blocks each write until `open` is set.
    struct Gated {
        open: Arc<AtomicBool>,
        bytes: Bytes,
    }
    impl Write for Gated {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            while !self.open.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
            }
            self.bytes.lock().unwrap().extend_from_slice(data);
            Ok(data.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    fn sink_writer() -> (Writer, Bytes) {
        let bytes: Bytes = Arc::new(Mutex::new(Vec::new()));
        (Writer::spawn(Throttled(Arc::clone(&bytes)), WRITER_BUDGET).unwrap(), bytes)
    }

    fn transport<R: AsyncRead + Unpin + Send>(rd: R, writer: Writer, limits: Limits) -> (GuardedTransport<R>, Arc<Supervisor>) {
        let sup = Supervisor::new(crate::supervisor::Bounds::DEFAULT);
        (GuardedTransport::with_limits(rd, writer, Arc::clone(&sup), limits), sup)
    }

    const DUP_PING: &[u8] = br#"{"jsonrpc":"2.0","id":5,"method":"ping","method":"ping"}"#;
    const GOOD_PING: &[u8] = br#"{"jsonrpc":"2.0","id":6,"method":"ping"}"#;

    fn replies(out: &Bytes) -> Vec<serde_json::Value> {
        let text = String::from_utf8(out.lock().unwrap().clone()).expect("utf8 output");
        text.lines().map(|l| serde_json::from_str(l).expect("each output line is JSON")).collect()
    }

    fn short(max_in_flight: usize) -> Limits {
        Limits { max_in_flight, write_deadline: Duration::from_millis(300), close_deadline: Duration::from_millis(300) }
    }

    fn ping(id: i64) -> Vec<u8> {
        format!("{{\"jsonrpc\":\"2.0\",\"id\":{id},\"method\":\"ping\"}}\n").into_bytes()
    }

    fn answer(id: i64) -> TxJsonRpcMessage<RoleServer> {
        TxJsonRpcMessage::<RoleServer>::error(ErrorData::invalid_request("answer", None), Some(RequestId::Number(id)))
    }

    fn request_id(message: RxJsonRpcMessage<RoleServer>) -> RequestId {
        match message {
            JsonRpcMessage::Request(r) => r.id,
            _ => panic!("expected a request"),
        }
    }

    /// CONTRACT: one rejected frame produces exactly ONE reply line, even when `receive` is cancelled many times while the reply is being
    /// written and the writer accepts 3 bytes at a time.
    #[tokio::test]
    async fn rejected_frame_reply_is_written_exactly_once_under_cancellation_and_short_writes() {
        let (w, out) = sink_writer();
        let (rd, mut peer) = tokio::io::duplex(4096);
        let (mut t, _sup) = transport(rd, w, Limits::DEFAULT);
        peer.write_all(DUP_PING).await.unwrap();
        peer.write_all(b"\n").await.unwrap();
        for _ in 0..300 {
            let _ = tokio::time::timeout(Duration::from_millis(2), t.receive()).await;
        }
        let lines = replies(&out);
        assert_eq!(lines.len(), 1, "expected exactly one reply line, got {lines:?}");
        assert_eq!(lines[0]["id"], 5);
        assert_eq!(lines[0]["error"]["code"], -32600);
        assert!(lines[0].get("result").is_none());
    }

    /// CONTRACT: a valid frame after a rejected one is delivered to the SDK, and the rejected one still got exactly one reply.
    #[tokio::test]
    async fn valid_frame_after_a_rejected_frame_is_delivered() {
        let (w, out) = sink_writer();
        let (rd, mut peer) = tokio::io::duplex(4096);
        let (mut t, _sup) = transport(rd, w, Limits::DEFAULT);
        for f in [DUP_PING, GOOD_PING] {
            peer.write_all(f).await.unwrap();
            peer.write_all(b"\n").await.unwrap();
        }
        assert!(matches!(t.receive().await.expect("the valid frame is delivered"), JsonRpcMessage::Request(_)));
        let lines = replies(&out);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0]["id"], 5);
    }

    /// CONTRACT: when stdin reaches EOF right after a rejected frame, the reply is flushed BEFORE `receive` reports the end.
    #[tokio::test]
    async fn eof_right_after_a_rejected_frame_still_flushes_its_reply() {
        let (w, out) = sink_writer();
        let (rd, mut peer) = tokio::io::duplex(4096);
        let (mut t, sup) = transport(rd, w, Limits::DEFAULT);
        peer.write_all(DUP_PING).await.unwrap();
        peer.write_all(b"\n").await.unwrap();
        drop(peer);
        assert!(t.receive().await.is_none());
        let lines = replies(&out);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0]["id"], 5);
        assert!(!sup.is_terminal(), "a normal EOF is not a terminal failure");
    }

    /// CONTRACT: an unfinished frame (no newline) at EOF is dropped without a reply and without a hang.
    #[tokio::test]
    async fn unfinished_frame_at_eof_is_dropped_silently() {
        let (w, out) = sink_writer();
        let (rd, mut peer) = tokio::io::duplex(4096);
        let (mut t, _sup) = transport(rd, w, Limits::DEFAULT);
        peer.write_all(GOOD_PING).await.unwrap(); // no newline
        drop(peer);
        assert!(t.receive().await.is_none());
        assert!(replies(&out).is_empty());
    }

    /// CONTRACT: a frame over the cap is dropped without a reply and the next frame is still read (the stream stays in sync).
    #[tokio::test]
    async fn oversized_frame_is_dropped_and_the_next_frame_is_delivered() {
        let (w, out) = sink_writer();
        let (rd, mut peer) = tokio::io::duplex(64 * 1024);
        let (mut t, _sup) = transport(rd, w, Limits::DEFAULT);
        peer.write_all(&vec![b'x'; MAX_FRAME_BYTES + 1000]).await.unwrap();
        peer.write_all(b"\n").await.unwrap();
        peer.write_all(GOOD_PING).await.unwrap();
        peer.write_all(b"\n").await.unwrap();
        assert!(matches!(t.receive().await.expect("the next frame is delivered"), JsonRpcMessage::Request(_)));
        assert!(replies(&out).is_empty());
    }

    // ---- CR-01: session bounds ---------------------------------------------------------------------------------------------------------

    /// CONTRACT: at most `max_in_flight` requests are handed over; the next one waits (stdin is not read) until an answer for an admitted
    /// id has been written.
    #[tokio::test]
    async fn admission_waits_for_a_free_slot() {
        let (w, _out) = sink_writer();
        let (rd, mut peer) = tokio::io::duplex(4096);
        let (mut t, _sup) = transport(rd, w, short(2));
        for id in 1..=3 {
            peer.write_all(&ping(id)).await.unwrap();
        }
        assert_eq!(request_id(t.receive().await.unwrap()), RequestId::Number(1));
        assert_eq!(request_id(t.receive().await.unwrap()), RequestId::Number(2));
        assert!(tokio::time::timeout(Duration::from_millis(300), t.receive()).await.is_err(), "the third request waits for a slot");
        t.send(answer(1)).await.unwrap();
        let third = tokio::time::timeout(Duration::from_secs(2), t.receive()).await.expect("a slot was freed").unwrap();
        assert_eq!(request_id(third), RequestId::Number(3));
    }

    /// CONTRACT (CR-01): there is no time-based release. A slot whose answer never comes stays charged.
    #[tokio::test]
    async fn an_unanswered_slot_is_never_released_by_time() {
        let (w, _out) = sink_writer();
        let (rd, mut peer) = tokio::io::duplex(4096);
        let (mut t, sup) = transport(rd, w, short(1));
        peer.write_all(&ping(1)).await.unwrap();
        peer.write_all(&ping(2)).await.unwrap();
        assert_eq!(request_id(t.receive().await.unwrap()), RequestId::Number(1));
        assert!(tokio::time::timeout(Duration::from_secs(1), t.receive()).await.is_err(), "slot 1 must stay charged");
        assert_eq!(sup.admitted_count(), 1);
    }

    /// CONTRACT: a request whose id is still active is dropped without an answer; after the answer the id is free again (2026-07-28: only an id
    /// that has not yet received a response is forbidden; the two older versions forbid every reuse, which the guard does not police: each
    /// admission still gets exactly one answer).
    #[tokio::test]
    async fn a_request_with_an_active_id_is_dropped() {
        let (w, out) = sink_writer();
        let (rd, mut peer) = tokio::io::duplex(4096);
        let (mut t, _sup) = transport(rd, w, short(8));
        for id in [7, 7, 8] {
            peer.write_all(&ping(id)).await.unwrap();
        }
        assert_eq!(request_id(t.receive().await.unwrap()), RequestId::Number(7));
        assert_eq!(request_id(t.receive().await.unwrap()), RequestId::Number(8), "the second request with id 7 was dropped");
        assert!(replies(&out).is_empty(), "the dropped request gets no answer of its own");
        t.send(answer(7)).await.unwrap();
        peer.write_all(&ping(7)).await.unwrap();
        assert_eq!(request_id(t.receive().await.unwrap()), RequestId::Number(7), "the id is free again after its answer");
        t.send(answer(7)).await.unwrap();
        assert_eq!(replies(&out).len(), 2, "one answer per admission");
    }

    /// CONTRACT (CR-01 duplicate terminal response): a malformed frame that carries an ACTIVE id gets no guard reply, so the admitted
    /// request keeps exactly one answer.
    #[tokio::test]
    async fn a_rejection_for_an_active_id_is_suppressed() {
        let (w, out) = sink_writer();
        let (rd, mut peer) = tokio::io::duplex(4096);
        let (mut t, _sup) = transport(rd, w, short(8));
        peer.write_all(&ping(5)).await.unwrap();
        assert_eq!(request_id(t.receive().await.unwrap()), RequestId::Number(5));
        peer.write_all(DUP_PING).await.unwrap(); // id 5, duplicate key
        peer.write_all(b"\n").await.unwrap();
        peer.write_all(&ping(9)).await.unwrap();
        assert_eq!(request_id(t.receive().await.unwrap()), RequestId::Number(9));
        assert!(replies(&out).is_empty(), "no second terminal message for the active id 5");
    }

    /// CONTRACT (R31-02, replaces the CR-01 rule): the id stays reserved while the answer is written and is freed only after the complete write.
    /// Staged with a blocked writer: the write has started, the bytes are not out, and the id is still reserved.
    #[tokio::test]
    async fn the_id_stays_reserved_while_the_line_is_written_and_is_freed_after_the_complete_write() {
        let open = Arc::new(AtomicBool::new(false));
        let bytes: Bytes = Arc::new(Mutex::new(Vec::new()));
        let w = Writer::spawn(Gated { open: Arc::clone(&open), bytes: Arc::clone(&bytes) }, WRITER_BUDGET).unwrap();
        let (rd, mut peer) = tokio::io::duplex(4096);
        let (mut t, sup) = transport(rd, w, Limits::DEFAULT);
        peer.write_all(&ping(1)).await.unwrap();
        assert_eq!(request_id(t.receive().await.unwrap()), RequestId::Number(1));
        let send = tokio::spawn(t.send(answer(1)));
        let start = Instant::now();
        while !sup.is_writing(&RequestId::Number(1)) && start.elapsed() < Duration::from_secs(2) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert!(sup.is_writing(&RequestId::Number(1)), "the write has started");
        assert!(sup.is_active(&RequestId::Number(1)), "R31-02: the id is NOT freed at dequeue");
        assert!(bytes.lock().unwrap().is_empty(), "the answer bytes are still blocked in the writer");
        open.store(true, Ordering::SeqCst);
        send.await.unwrap().unwrap();
        assert!(!sup.is_active(&RequestId::Number(1)), "freed after the complete write");
        assert_eq!(bytes.lock().unwrap().iter().filter(|b| **b == b'\n').count(), 1);
    }

    /// CONTRACT (CR-01 partial write): after a failed write the session is terminal: `send` fails, `receive` reports the end, the stream
    /// holds only the bytes written before the failure, and a later answer is never written.
    #[tokio::test]
    async fn a_partial_write_ends_the_session_and_nothing_follows() {
        let bytes: Bytes = Arc::new(Mutex::new(Vec::new()));
        let w = Writer::spawn(PartialThenFail { ok: 5, bytes: Arc::clone(&bytes) }, WRITER_BUDGET).unwrap();
        let (rd, mut peer) = tokio::io::duplex(4096);
        let (mut t, sup) = transport(rd, w, short(8));
        peer.write_all(&ping(1)).await.unwrap();
        peer.write_all(&ping(2)).await.unwrap();
        assert_eq!(request_id(t.receive().await.unwrap()), RequestId::Number(1));
        assert_eq!(request_id(t.receive().await.unwrap()), RequestId::Number(2));
        assert!(t.send(answer(1)).await.is_err());
        assert!(t.send(answer(2)).await.is_err(), "no later answer on a corrupted stream");
        assert!(t.receive().await.is_none());
        assert!(sup.is_terminal());
        assert_eq!(bytes.lock().unwrap().len(), 5, "only the bytes before the failure");
    }

    /// CONTRACT: a write that does not finish within `write_deadline` fails and ends the session; later writes are refused; `close`
    /// returns within its deadline although the writer thread is still blocked.
    #[tokio::test]
    async fn a_stdout_that_is_not_read_ends_the_session_in_bounded_time() {
        let w = Writer::spawn(Stuck, WRITER_BUDGET).unwrap();
        let (rd, mut peer) = tokio::io::duplex(4096);
        let (mut t, sup) = transport(rd, w, short(8));
        peer.write_all(&ping(1)).await.unwrap();
        assert_eq!(request_id(t.receive().await.unwrap()), RequestId::Number(1));
        let started = Instant::now();
        let sent = tokio::time::timeout(Duration::from_secs(3), t.send(answer(1))).await.expect("the write deadline applies");
        assert!(sent.is_err());
        peer.write_all(&ping(2)).await.unwrap();
        assert!(tokio::time::timeout(Duration::from_secs(1), t.receive()).await.expect("no hang").is_none());
        assert!(tokio::time::timeout(Duration::from_secs(1), t.send(answer(2))).await.expect("no hang").is_err());
        assert!(tokio::time::timeout(Duration::from_secs(3), t.close()).await.is_ok(), "close is bounded");
        assert!(started.elapsed() < Duration::from_secs(3));
        assert!(sup.is_terminal());
    }

    /// CONTRACT: a rejection reply that cannot be written also ends the session instead of blocking `receive` forever.
    #[tokio::test]
    async fn a_rejection_reply_to_a_stuck_stdout_ends_the_session() {
        let w = Writer::spawn(Stuck, WRITER_BUDGET).unwrap();
        let (rd, mut peer) = tokio::io::duplex(4096);
        let (mut t, _sup) = transport(rd, w, short(8));
        peer.write_all(DUP_PING).await.unwrap();
        peer.write_all(b"\n").await.unwrap();
        assert!(tokio::time::timeout(Duration::from_secs(3), t.receive()).await.expect("no hang").is_none());
    }

    /// CONTRACT: `close` waits until everything already queued is written (staged with a blocked writer, so the order is deterministic).
    #[tokio::test]
    async fn close_flushes_the_queue() {
        let open = Arc::new(AtomicBool::new(false));
        let bytes: Bytes = Arc::new(Mutex::new(Vec::new()));
        let w = Writer::spawn(Gated { open: Arc::clone(&open), bytes: Arc::clone(&bytes) }, WRITER_BUDGET).unwrap();
        let probe = w.clone();
        let (rd, mut peer) = tokio::io::duplex(4096);
        let (mut t, _sup) = transport(rd, w, Limits { close_deadline: Duration::from_secs(5), ..short(8) });
        peer.write_all(&ping(1)).await.unwrap();
        assert_eq!(request_id(t.receive().await.unwrap()), RequestId::Number(1));
        let send = tokio::spawn(t.send(answer(1)));
        let start = Instant::now();
        while probe.queued_bytes() == 0 && start.elapsed() < Duration::from_secs(2) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert!(probe.queued_bytes() > 0, "the answer is queued behind the blocked writer");
        let release = open.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(150)).await;
            release.store(true, Ordering::SeqCst);
        });
        t.close().await.unwrap();
        assert_eq!(
            bytes.lock().unwrap().iter().filter(|b| **b == b'\n').count(),
            1,
            "close returned only after the queued line was written"
        );
        send.await.unwrap().unwrap();
    }

    /// Each write takes 120 ms; never stuck, just slow.
    struct Slow(Bytes);
    impl Write for Slow {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            std::thread::sleep(Duration::from_millis(120));
            self.0.lock().unwrap().extend_from_slice(data);
            Ok(data.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    /// CONTRACT (CR-01 review): the write deadline counts from the START of a write, not from queueing. Four answers queued behind a
    /// slow-but-reading host (4 x 120 ms = 480 ms in total) all succeed with a 300 ms write deadline.
    #[tokio::test]
    async fn queue_time_does_not_count_against_the_write_deadline() {
        let bytes: Bytes = Arc::new(Mutex::new(Vec::new()));
        let w = Writer::spawn(Slow(Arc::clone(&bytes)), WRITER_BUDGET).unwrap();
        let (rd, mut peer) = tokio::io::duplex(4096);
        let (mut t, sup) = transport(rd, w, short(8));
        for id in 1..=4 {
            peer.write_all(&ping(id)).await.unwrap();
        }
        for id in 1..=4 {
            assert_eq!(request_id(t.receive().await.unwrap()), RequestId::Number(id));
        }
        let sends: Vec<_> = (1..=4).map(|id| tokio::spawn(t.send(answer(id)))).collect();
        for s in sends {
            s.await.unwrap().expect("a slow reader must not end the session");
        }
        assert!(!sup.is_terminal());
        assert_eq!(bytes.lock().unwrap().iter().filter(|b| **b == b'\n').count(), 4);
    }

    /// CONTRACT (CR-01 review): a send future dropped before its first poll still frees the id (no leak into the admission watchdog).
    #[tokio::test]
    async fn a_send_future_dropped_before_its_first_poll_frees_the_id() {
        let (w, _out) = sink_writer();
        let (rd, mut peer) = tokio::io::duplex(4096);
        let (mut t, sup) = transport(rd, w, short(8));
        peer.write_all(&ping(1)).await.unwrap();
        assert_eq!(request_id(t.receive().await.unwrap()), RequestId::Number(1));
        assert!(sup.is_active(&RequestId::Number(1)));
        drop(t.send(answer(1)));
        assert!(!sup.is_active(&RequestId::Number(1)));
    }

    fn cancel(id: i64) -> Vec<u8> {
        format!("{{\"jsonrpc\":\"2.0\",\"method\":\"notifications/cancelled\",\"params\":{{\"requestId\":{id}}}}}\n").into_bytes()
    }

    async fn nothing_arrives<R: AsyncRead + Unpin + Send>(t: &mut GuardedTransport<R>) {
        assert!(tokio::time::timeout(Duration::from_millis(300), t.receive()).await.is_err(), "no message may be delivered");
    }

    /// CONTRACT (CR-01 cancellation, MCP 2025-06-18 / 2025-11-25 / 2026-07-28): a cancelled ADMITTED request gets no wire response, but its
    /// slot stays charged until the SDK's answer retires it (internal terminal accounting is separate from the wire).
    #[tokio::test]
    async fn cancel_of_an_admitted_request_suppresses_its_answer_but_keeps_the_slot_until_it_retires() {
        let (w, out) = sink_writer();
        let (rd, mut peer) = tokio::io::duplex(4096);
        let (mut t, sup) = transport(rd, w, short(8));
        peer.write_all(&ping(1)).await.unwrap();
        assert_eq!(request_id(t.receive().await.unwrap()), RequestId::Number(1));
        peer.write_all(&cancel(1)).await.unwrap();
        nothing_arrives(&mut t).await;
        assert!(sup.is_active(&RequestId::Number(1)), "the slot stays charged until the work retires");
        t.send(answer(1)).await.unwrap();
        assert!(!sup.is_active(&RequestId::Number(1)), "the retirement frees the slot");
        assert!(replies(&out).is_empty(), "no wire response for a cancelled request");
    }

    /// CONTRACT: a cancel for an unknown id is ignored and never sticks to a later request (the cancel arrives, the request comes later).
    #[tokio::test]
    async fn a_cancel_that_arrives_before_its_request_is_ignored_and_does_not_stick() {
        let (w, out) = sink_writer();
        let (rd, mut peer) = tokio::io::duplex(4096);
        let (mut t, _sup) = transport(rd, w, short(8));
        peer.write_all(&cancel(7)).await.unwrap();
        nothing_arrives(&mut t).await; // the cancel is fully read and dropped BEFORE the request exists
        peer.write_all(&ping(7)).await.unwrap();
        assert_eq!(request_id(t.receive().await.unwrap()), RequestId::Number(7));
        t.send(answer(7)).await.unwrap();
        assert_eq!(replies(&out).len(), 1, "the early cancel did not suppress the later request");
    }

    /// CONTRACT (S3): a cancel for a request that is already ANSWERED is ignored. It is read and handled in its own step, apart from the
    /// arrival of any later request, and it neither sticks to a later request nor re-opens the id.
    #[tokio::test]
    async fn a_late_cancel_of_an_answered_request_is_ignored_in_its_own_step() {
        let (w, out) = sink_writer();
        let (rd, mut peer) = tokio::io::duplex(4096);
        let (mut t, sup) = transport(rd, w, short(8));
        peer.write_all(&ping(7)).await.unwrap();
        assert_eq!(request_id(t.receive().await.unwrap()), RequestId::Number(7));
        t.send(answer(7)).await.unwrap();
        assert!(!sup.is_active(&RequestId::Number(7)));
        peer.write_all(&cancel(7)).await.unwrap(); // late, alone
        nothing_arrives(&mut t).await; // read and ignored; no later request exists yet
        peer.write_all(&ping(8)).await.unwrap(); // a later request, a fresh id
        assert_eq!(request_id(t.receive().await.unwrap()), RequestId::Number(8));
        t.send(answer(8)).await.unwrap();
        assert_eq!(replies(&out).len(), 2, "both answers were written; the late cancel stuck to nothing");
    }

    /// CONTRACT (S1, reported failure mechanism A): ping 3 is cancelled and retired (its answer is suppressed, so the client never got a response).
    /// A malformed frame that reuses id 3 gets NO rejection (the old code wrote a -32600 reply for it). That is a violation under every supported
    /// version: the process ends with the id-violation mark.
    #[tokio::test]
    async fn a_malformed_frame_with_a_cancelled_and_retired_id_gets_no_reply_and_ends_the_session() {
        let (w, out) = sink_writer();
        let (rd, mut peer) = tokio::io::duplex(4096);
        let (mut t, sup) = transport(rd, w, short(8));
        peer.write_all(&ping(3)).await.unwrap();
        assert_eq!(request_id(t.receive().await.unwrap()), RequestId::Number(3));
        peer.write_all(&cancel(3)).await.unwrap();
        nothing_arrives(&mut t).await;
        t.send(answer(3)).await.unwrap(); // retired, answer suppressed
        peer.write_all(br#"{"jsonrpc":"2.0","id":3,"method":"ping","method":"ping"}"#).await.unwrap();
        peer.write_all(b"\n").await.unwrap();
        assert!(t.receive().await.is_none(), "the session ends");
        assert!(sup.id_violation() && sup.is_terminal());
        assert!(replies(&out).is_empty(), "no rejection for the cancelled id: {:?}", replies(&out));
    }

    /// CONTRACT (S1, mechanism B): a VALID request that reuses the id of a cancelled, retired request is not admitted (a cancelled admission is
    /// never resurrected) and gets no reply; the process ends.
    #[tokio::test]
    async fn a_valid_request_with_a_cancelled_id_is_not_admitted() {
        let (w, out) = sink_writer();
        let (rd, mut peer) = tokio::io::duplex(4096);
        let (mut t, sup) = transport(rd, w, short(8));
        peer.write_all(&ping(3)).await.unwrap();
        assert_eq!(request_id(t.receive().await.unwrap()), RequestId::Number(3));
        peer.write_all(&cancel(3)).await.unwrap();
        nothing_arrives(&mut t).await;
        t.send(answer(3)).await.unwrap();
        peer.write_all(&ping(3)).await.unwrap();
        assert!(t.receive().await.is_none());
        assert!(sup.id_violation());
        assert!(!sup.is_active(&RequestId::Number(3)));
        assert!(replies(&out).is_empty());
    }

    /// CONTRACT (S1, mechanism C): an id that was parked and then cancelled never gets a response. A later frame with it is a violation.
    #[tokio::test]
    async fn a_parked_then_cancelled_id_is_a_violation_when_reused() {
        let (w, out) = sink_writer();
        let (rd, mut peer) = tokio::io::duplex(4096);
        let (mut t, sup) = transport(rd, w, short(1));
        peer.write_all(&ping(1)).await.unwrap();
        assert_eq!(request_id(t.receive().await.unwrap()), RequestId::Number(1));
        peer.write_all(&ping(2)).await.unwrap(); // parked
        peer.write_all(&cancel(2)).await.unwrap(); // removed from the parking lot
        nothing_arrives(&mut t).await;
        assert_eq!(t.parked.len(), 0);
        peer.write_all(&ping(2)).await.unwrap(); // reuse of the cancelled id
        assert!(t.receive().await.is_none(), "not admitted; the process ends");
        assert!(sup.id_violation());
        assert!(replies(&out).is_empty(), "no reply of any kind for id 2: {:?}", replies(&out));
    }

    /// CONTRACT (S1): an ANSWERED id is not a violation (2026-07-28 allows the reuse). A malformed frame with it is rejected once, as the answer
    /// of that new frame; the earlier answer is already written, so there are never two terminal messages for one request.
    #[tokio::test]
    async fn a_malformed_frame_with_an_answered_id_is_rejected_once_as_a_new_frame() {
        let (w, out) = sink_writer();
        let (rd, mut peer) = tokio::io::duplex(4096);
        let (mut t, sup) = transport(rd, w, short(8));
        peer.write_all(&ping(1)).await.unwrap();
        assert_eq!(request_id(t.receive().await.unwrap()), RequestId::Number(1));
        t.send(answer(1)).await.unwrap();
        peer.write_all(br#"{"jsonrpc":"2.0","id":1,"method":"ping","method":"ping"}"#).await.unwrap();
        peer.write_all(b"\n").await.unwrap();
        nothing_arrives(&mut t).await;
        assert!(!sup.id_violation());
        assert_eq!(replies(&out).iter().filter(|v| v["id"] == 1).count(), 2, "one answer and one rejection, one per frame");
    }

    /// CONTRACT (S1): a cancel that did nothing (unknown or finished id) is not remembered, so it never turns a later request into a violation.
    #[tokio::test]
    async fn a_cancel_of_a_finished_id_is_not_remembered() {
        let (w, _out) = sink_writer();
        let (rd, mut peer) = tokio::io::duplex(4096);
        let (mut t, sup) = transport(rd, w, short(8));
        peer.write_all(&cancel(9)).await.unwrap(); // unknown
        peer.write_all(&ping(9)).await.unwrap();
        assert_eq!(request_id(t.receive().await.unwrap()), RequestId::Number(9));
        t.send(answer(9)).await.unwrap();
        peer.write_all(&cancel(9)).await.unwrap(); // finished
        peer.write_all(&ping(9)).await.unwrap();
        assert_eq!(request_id(t.receive().await.unwrap()), RequestId::Number(9));
        assert!(!sup.id_violation());
    }

    /// CONTRACT (S1): the memory of cancelled ids is bounded. After many more than `CANCELLED_IDS_MAX` ids, both containers stay at the cap and
    /// their capacity does not grow; the oldest id is no longer recognised (the stated limit).
    #[test]
    fn the_cancelled_id_memory_is_bounded_and_forgets_the_oldest() {
        let mut u = CancelledIds::new(CANCELLED_IDS_MAX);
        let (set_cap, order_cap) = (u.set.capacity(), u.order.capacity());
        for i in 0..(CANCELLED_IDS_MAX as i64 * 3) {
            u.insert(&RequestId::Number(i));
            assert!(u.set.len() <= CANCELLED_IDS_MAX && u.order.len() <= CANCELLED_IDS_MAX);
        }
        assert_eq!(u.set.len(), CANCELLED_IDS_MAX);
        assert!(u.set.capacity() <= set_cap && u.order.capacity() <= order_cap, "no growth");
        assert!(u.contains(&RequestId::Number(CANCELLED_IDS_MAX as i64 * 3 - 1)));
        assert!(!u.contains(&RequestId::Number(0)), "the oldest entry left the window");
        let long = RequestId::String("x".repeat(15_000).into());
        u.insert(&long);
        assert!(u.contains(&long), "a long id costs one entry");
    }

    /// Cancels and retires the requests `ids` one after the other (each answer is suppressed), then runs one extra request (id `SENTINEL`) so that the last cancel is read, and answers it. After it returns, every id of `ids` was cancelled and never got a response.
    async fn cancel_and_retire_all<R: AsyncRead + Unpin + Send>(
        t: &mut GuardedTransport<R>,
        peer: &mut tokio::io::DuplexStream,
        ids: std::ops::Range<i64>,
    ) {
        const SENTINEL: i64 = 9_000_000;
        let mut prev: Option<i64> = None;
        for i in ids.chain(std::iter::once(SENTINEL)) {
            peer.write_all(&ping(i)).await.unwrap();
            assert_eq!(request_id(t.receive().await.unwrap()), RequestId::Number(i));
            if let Some(p) = prev {
                t.send(answer(p)).await.unwrap(); // the cancel of `p` was read by the receive above: its answer is suppressed
            }
            if i != SENTINEL {
                peer.write_all(&cancel(i)).await.unwrap();
            }
            prev = Some(i);
        }
        t.send(answer(SENTINEL)).await.unwrap();
    }

    /// CONTRACT (S1 final reconciliation, response ownership): when the window has passed, a forgotten cancelled id is served as a NEW request. It
    /// gets exactly one answer, written under its own id. The old cancellation does not stick to the new request (its answer is NOT suppressed).
    /// The ids that are still inside the window stay a violation.
    #[tokio::test]
    async fn a_forgotten_cancelled_id_is_a_new_request_with_its_own_single_answer() {
        let (w, out) = sink_writer();
        let (rd, mut peer) = tokio::io::duplex(64 * 1024);
        let (mut t, sup) = transport(rd, w, short(8));
        cancel_and_retire_all(&mut t, &mut peer, 0..(CANCELLED_IDS_MAX as i64 + 1)).await; // ids 0..=1024: id 0 left the window
        assert!(replies(&out).iter().all(|v| v["id"] == 9_000_000), "every cancelled answer was suppressed");
        peer.write_all(&ping(0)).await.unwrap();
        assert_eq!(request_id(t.receive().await.unwrap()), RequestId::Number(0), "the forgotten id is a new request");
        assert!(!sup.id_violation());
        t.send(answer(0)).await.unwrap();
        assert_eq!(replies(&out).iter().filter(|v| v["id"] == 0).count(), 1, "exactly one answer, under its own id, not suppressed");
        // an id inside the window is still a violation
        peer.write_all(&ping(CANCELLED_IDS_MAX as i64)).await.unwrap();
        assert!(t.receive().await.is_none());
        assert!(sup.id_violation());
    }

    /// CONTRACT (S1 final reconciliation, response ownership): an id that is cancelled but still ADMITTED is never admitted again, however many
    /// later cancellations pushed it out of the window. The first request keeps its one (suppressed) answer; the frame that reuses the id is
    /// dropped without a reply. After the id is retired, a new request with it is served on its own, with no leftover cancel mark.
    #[tokio::test]
    async fn eviction_never_lets_a_pending_cancelled_id_be_admitted_twice() {
        let (w, out) = sink_writer();
        let (rd, mut peer) = tokio::io::duplex(64 * 1024);
        let (mut t, sup) = transport(rd, w, short(8));
        peer.write_all(&ping(7)).await.unwrap();
        assert_eq!(request_id(t.receive().await.unwrap()), RequestId::Number(7));
        peer.write_all(&cancel(7)).await.unwrap(); // cancelled, still admitted (its answer is not taken yet)
        cancel_and_retire_all(&mut t, &mut peer, 100..(100 + CANCELLED_IDS_MAX as i64 + 50)).await; // id 7 is pushed out of the window
        assert!(sup.is_active(&RequestId::Number(7)), "the pending admission is untouched by the eviction");
        peer.write_all(&ping(7)).await.unwrap(); // the reuse while the first is pending
        nothing_arrives(&mut t).await;
        assert!(!sup.id_violation(), "the active id is dropped, not a violation");
        assert!(replies(&out).iter().all(|v| v["id"] != 7), "no reply for 7 yet");
        t.send(answer(7)).await.unwrap(); // the answer of the FIRST request: still cancelled, so suppressed
        assert!(replies(&out).iter().all(|v| v["id"] != 7), "the first request's answer stays suppressed");
        peer.write_all(&ping(7)).await.unwrap(); // now retired and forgotten: a new request
        assert_eq!(request_id(t.receive().await.unwrap()), RequestId::Number(7));
        t.send(answer(7)).await.unwrap();
        assert_eq!(replies(&out).iter().filter(|v| v["id"] == 7).count(), 1, "the new request gets exactly one answer");
    }

    /// A stdout that blocks inside `write` until the test lets it go, and can then fail. It makes an ACTIVE write observable (R31-02).
    struct Gate {
        bytes: Bytes,
        go: Arc<Mutex<std::sync::mpsc::Receiver<bool>>>,
    }
    impl Write for Gate {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            let keep_going = self.go.lock().unwrap().recv().unwrap_or(false);
            if !keep_going {
                return Err(io::Error::new(io::ErrorKind::BrokenPipe, "test: the host went away"));
            }
            self.bytes.lock().unwrap().extend_from_slice(data);
            Ok(data.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    type GateTransport =
        (GuardedTransport<tokio::io::DuplexStream>, Arc<Supervisor>, tokio::io::DuplexStream, Writer, std::sync::mpsc::Sender<bool>, Bytes);

    fn gated() -> GateTransport {
        let bytes: Bytes = Arc::new(Mutex::new(Vec::new()));
        let (go_tx, go_rx) = std::sync::mpsc::channel::<bool>();
        let w = Writer::spawn(Gate { bytes: Arc::clone(&bytes), go: Arc::new(Mutex::new(go_rx)) }, WRITER_BUDGET).unwrap();
        let (rd, peer) = tokio::io::duplex(64 * 1024);
        let limits = Limits { max_in_flight: 8, write_deadline: Duration::from_secs(5), close_deadline: Duration::from_millis(300) };
        let (t, sup) = transport(rd, w.clone(), limits);
        (t, sup, peer, w, go_tx, bytes)
    }

    /// Admits request 1, starts its answer and returns once the writer is INSIDE the write of that answer.
    async fn start_active_write(
        t: &mut GuardedTransport<tokio::io::DuplexStream>,
        peer: &mut tokio::io::DuplexStream,
        w: &Writer,
    ) -> tokio::task::JoinHandle<std::io::Result<()>> {
        peer.write_all(&ping(1)).await.unwrap();
        assert_eq!(request_id(t.receive().await.unwrap()), RequestId::Number(1));
        let send = tokio::spawn(t.send(answer(1)));
        for _ in 0..400 {
            if w.writing_since().is_some() {
                return send;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("the write never started");
    }

    /// CONTRACT (R31-02): the id of an answer that is being WRITTEN stays reserved to its admission until the write is complete. A new request with
    /// that id is not admitted meanwhile. It is served once, after the answer is complete (a client that has read a whole answer may legally reuse the
    /// id under 2026-07-28, so the frame is held, not lost).
    #[tokio::test]
    async fn an_id_stays_reserved_while_its_answer_is_being_written() {
        let (mut t, sup, mut peer, w, go, bytes) = gated();
        let send = start_active_write(&mut t, &mut peer, &w).await;
        assert!(sup.is_active(&RequestId::Number(1)), "the admission lives until the write is complete");
        peer.write_all(&ping(1)).await.unwrap();
        nothing_arrives(&mut t).await;
        assert!(bytes.lock().unwrap().is_empty(), "the write is still blocked");
        // `receive` is ALREADY waiting when the write ends: the parked request must be admitted without any new stdin line (EGM: no missed wakeup)
        let recv = tokio::time::timeout(Duration::from_secs(2), t.receive());
        let release = async {
            tokio::time::sleep(Duration::from_millis(100)).await;
            go.send(true).unwrap();
            send.await.unwrap().unwrap();
        };
        let (got, ()) = tokio::join!(recv, release);
        assert_eq!(request_id(got.expect("admitted without a new stdin line").unwrap()), RequestId::Number(1), "served after completion");
        let lines = String::from_utf8(bytes.lock().unwrap().clone()).unwrap();
        assert_eq!(lines.lines().count(), 1, "one complete answer so far");
        assert!(!sup.id_violation());
    }

    /// CONTRACT (R31-02): a MALFORMED frame with the id of an answer that is being written gets no rejection. Two terminal messages for one id
    /// are never written.
    #[tokio::test]
    async fn a_malformed_frame_with_an_id_that_is_being_written_gets_no_reply() {
        let (mut t, sup, mut peer, w, go, bytes) = gated();
        let send = start_active_write(&mut t, &mut peer, &w).await;
        peer.write_all(br#"{"jsonrpc":"2.0","id":1,"method":"ping","method":"ping"}"#).await.unwrap();
        peer.write_all(b"\n").await.unwrap();
        nothing_arrives(&mut t).await;
        go.send(true).unwrap();
        go.send(true).unwrap(); // a second permit: a rejection reply, if one were (wrongly) queued, must not stay blocked
        send.await.unwrap().unwrap();
        nothing_arrives(&mut t).await;
        let out = replies(&bytes);
        assert_eq!(out.iter().filter(|v| v["id"] == 1).count(), 1, "exactly one terminal message for id 1: {out:?}");
        assert!(!sup.id_violation());
    }

    /// CONTRACT (R31-02): a cancel that arrives once the first byte is out is ignored. The line is complete, and the cancel leaves no mark that would
    /// turn a later request with the id into a violation.
    #[tokio::test]
    async fn a_cancel_during_an_active_write_changes_nothing() {
        let (mut t, sup, mut peer, w, go, bytes) = gated();
        let send = start_active_write(&mut t, &mut peer, &w).await;
        peer.write_all(&cancel(1)).await.unwrap();
        nothing_arrives(&mut t).await; // the cancel is read here
        go.send(true).unwrap();
        send.await.unwrap().unwrap();
        assert_eq!(replies(&bytes).iter().filter(|v| v["id"] == 1).count(), 1, "the answer was written whole");
        assert!(!sup.is_active(&RequestId::Number(1)), "retired after the complete write");
        peer.write_all(&ping(1)).await.unwrap();
        assert_eq!(request_id(tokio::time::timeout(Duration::from_secs(2), t.receive()).await.unwrap().unwrap()), RequestId::Number(1));
        assert!(!sup.id_violation(), "the ignored cancel is not remembered");
    }

    /// CONTRACT (R31-02): a complete write retires the admission (charge freed, id reusable). A failed write ends the session and retires it too.
    #[tokio::test]
    async fn a_complete_write_retires_the_admission_and_a_failed_write_ends_the_session() {
        let (mut t, sup, mut peer, w, go, _bytes) = gated();
        let send = start_active_write(&mut t, &mut peer, &w).await;
        assert_eq!(sup.admitted_count(), 1);
        go.send(true).unwrap();
        send.await.unwrap().unwrap();
        assert_eq!(sup.admitted_count(), 0, "charge released after the complete write");
        // second admission: the host goes away during the write
        peer.write_all(&ping(2)).await.unwrap();
        assert_eq!(request_id(t.receive().await.unwrap()), RequestId::Number(2));
        let send = tokio::spawn(t.send(answer(2)));
        go.send(false).unwrap();
        assert!(send.await.unwrap().is_err(), "the failed write is reported");
        assert!(sup.is_terminal());
        assert!(!sup.is_active(&RequestId::Number(2)), "retired on the failure too");
        assert!(t.receive().await.is_none(), "nothing is served after a failed write");
    }

    /// CONTRACT (S2): a cancel that names a PARKED `initialize` is ignored: the request is not dropped and is answered when it is admitted.
    #[tokio::test]
    async fn a_cancel_of_a_parked_initialize_is_ignored() {
        let (w, _out) = sink_writer();
        let (rd, mut peer) = tokio::io::duplex(4096);
        let (mut t, sup) = transport(rd, w, short(1));
        peer.write_all(&ping(1)).await.unwrap();
        assert_eq!(request_id(t.receive().await.unwrap()), RequestId::Number(1));
        let init = br#"{"jsonrpc":"2.0","id":2,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"0"}}}"#;
        peer.write_all(init).await.unwrap();
        peer.write_all(b"\n").await.unwrap();
        nothing_arrives(&mut t).await; // parked: the only slot is taken
        assert_eq!(t.parked.len(), 1);
        peer.write_all(&cancel(2)).await.unwrap();
        nothing_arrives(&mut t).await;
        assert_eq!(t.parked.len(), 1, "the cancel of a parked initialize is ignored");
        t.send(answer(1)).await.unwrap();
        assert!(!sup.is_active(&RequestId::Number(1)));
        assert_eq!(request_id(tokio::time::timeout(Duration::from_secs(2), t.receive()).await.unwrap().unwrap()), RequestId::Number(2));
    }

    /// CONTRACT: a cancel that arrives while every slot is taken is still read and honored (the table being full does not hide it).
    #[tokio::test]
    async fn a_cancel_behind_a_full_table_is_still_read_and_honored() {
        let (w, out) = sink_writer();
        let (rd, mut peer) = tokio::io::duplex(4096);
        let (mut t, sup) = transport(rd, w, short(1));
        peer.write_all(&ping(1)).await.unwrap();
        assert_eq!(request_id(t.receive().await.unwrap()), RequestId::Number(1));
        peer.write_all(&ping(2)).await.unwrap(); // waits (parked): the table is full
        peer.write_all(&cancel(1)).await.unwrap();
        nothing_arrives(&mut t).await;
        assert!(sup.is_active(&RequestId::Number(1)));
        t.send(answer(1)).await.unwrap(); // retires request 1 (response suppressed)
        assert!(replies(&out).is_empty());
        assert_eq!(request_id(tokio::time::timeout(Duration::from_secs(2), t.receive()).await.unwrap().unwrap()), RequestId::Number(2));
    }

    /// CONTRACT: a cancel for a request that is still waiting for a slot removes it silently (no response, never delivered).
    #[tokio::test]
    async fn a_cancel_removes_a_parked_request() {
        let (w, out) = sink_writer();
        let (rd, mut peer) = tokio::io::duplex(4096);
        let (mut t, _sup) = transport(rd, w, short(1));
        peer.write_all(&ping(1)).await.unwrap();
        assert_eq!(request_id(t.receive().await.unwrap()), RequestId::Number(1));
        peer.write_all(&ping(2)).await.unwrap();
        peer.write_all(&cancel(2)).await.unwrap();
        nothing_arrives(&mut t).await;
        t.send(answer(1)).await.unwrap();
        nothing_arrives(&mut t).await;
        assert_eq!(replies(&out).len(), 1, "only the answer to request 1");
    }

    /// CONTRACT: EOF is seen while every slot is taken, so the session ends instead of waiting for the slots.
    #[tokio::test]
    async fn eof_is_seen_while_the_table_is_full() {
        let (w, _out) = sink_writer();
        let (rd, mut peer) = tokio::io::duplex(4096);
        let (mut t, sup) = transport(rd, w, short(1));
        peer.write_all(&ping(1)).await.unwrap();
        assert_eq!(request_id(t.receive().await.unwrap()), RequestId::Number(1));
        drop(peer);
        assert!(tokio::time::timeout(Duration::from_secs(2), t.receive()).await.expect("EOF must not wait for the slot").is_none());
        assert!(sup.has_ended(), "the shutdown clock started");
    }

    /// CONTRACT: the lifecycle notification `initialized` is forwarded ONCE; duplicates and every other client notification are dropped.
    #[tokio::test]
    async fn initialized_is_forwarded_once_and_other_notifications_are_dropped() {
        let (w, _out) = sink_writer();
        let (rd, mut peer) = tokio::io::duplex(4096);
        let (mut t, _sup) = transport(rd, w, short(8));
        for n in [
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            r#"{"jsonrpc":"2.0","method":"notifications/progress","params":{"progressToken":1,"progress":1}}"#,
            r#"{"jsonrpc":"2.0","method":"notifications/roots/list_changed"}"#,
            r#"{"jsonrpc":"2.0","method":"notifications/x-unknown"}"#,
        ] {
            peer.write_all(n.as_bytes()).await.unwrap();
            peer.write_all(b"\n").await.unwrap();
        }
        peer.write_all(&ping(3)).await.unwrap();
        assert!(matches!(t.receive().await.unwrap(), JsonRpcMessage::Notification(_)), "initialized is forwarded once");
        assert_eq!(request_id(t.receive().await.unwrap()), RequestId::Number(3), "nothing else is delivered before the request");
    }

    /// CONTRACT (MCP 2025-06-18 and 2025-11-25: "The `initialize` request MUST NOT be cancelled by clients"): a cancel that names the
    /// `initialize` request is ignored; its answer is still written, so a misbehaving host cannot stall its own session.
    #[tokio::test]
    async fn a_cancel_of_the_initialize_request_is_ignored() {
        let (w, out) = sink_writer();
        let (rd, mut peer) = tokio::io::duplex(4096);
        let (mut t, _sup) = transport(rd, w, short(8));
        let init = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}"#;
        peer.write_all(init.as_bytes()).await.unwrap();
        peer.write_all(b"\n").await.unwrap();
        assert_eq!(request_id(t.receive().await.unwrap()), RequestId::Number(1));
        peer.write_all(&cancel(1)).await.unwrap();
        nothing_arrives(&mut t).await;
        t.send(answer(1)).await.unwrap();
        assert_eq!(replies(&out).len(), 1, "the initialize answer is written despite the cancel");
    }

    /// CONTRACT (bounded accounting): with one slot and 13 more requests behind it, at most `PARK_MAX` wait in memory at any time, stdin is
    /// not consumed beyond that, and every request is delivered exactly once and in arrival order as slots free up.
    #[tokio::test]
    async fn parked_requests_stay_bounded_and_nothing_is_lost_or_reordered() {
        let (w, _out) = sink_writer();
        let (rd, mut peer) = tokio::io::duplex(1 << 16);
        let (mut t, sup) = transport(rd, w, short(1));
        for id in 1..=14 {
            peer.write_all(&ping(id)).await.unwrap();
        }
        assert_eq!(request_id(t.receive().await.unwrap()), RequestId::Number(1));
        // Everything else is read until the parking lot is full, then reading stops.
        nothing_arrives(&mut t).await;
        assert_eq!(t.parked.len(), PARK_MAX, "parked requests are capped");
        assert!(sup.is_active(&RequestId::Number(1)));
        let mut delivered = vec![1];
        for next in 2..=14 {
            let done = *delivered.last().unwrap();
            t.send(answer(done)).await.unwrap(); // retire the one active request
            let got = tokio::time::timeout(Duration::from_secs(2), t.receive()).await.expect("a parked request is admitted").unwrap();
            assert_eq!(request_id(got), RequestId::Number(next), "arrival order");
            assert!(t.parked.len() <= PARK_MAX, "parked {} > cap", t.parked.len());
            delivered.push(next);
        }
        assert_eq!(delivered, (1..=14).collect::<Vec<i64>>());
    }

    /// CONTRACT (R2-01): a guard rejection for an id that is PARKED (waiting for a slot) is suppressed. That id has its one answer coming
    /// when it is admitted, so it must never get a second terminal message.
    #[tokio::test]
    async fn a_rejection_for_a_parked_id_is_suppressed() {
        let (w, out) = sink_writer();
        let (rd, mut peer) = tokio::io::duplex(4096);
        let (mut t, _sup) = transport(rd, w, short(1));
        peer.write_all(&ping(1)).await.unwrap();
        assert_eq!(request_id(t.receive().await.unwrap()), RequestId::Number(1));
        peer.write_all(&ping(2)).await.unwrap(); // parked: the only slot is taken
        nothing_arrives(&mut t).await;
        assert_eq!(t.parked.len(), 1);
        peer.write_all(br#"{"jsonrpc":"2.0","id":2,"method":"ping","method":"ping"}"#).await.unwrap();
        peer.write_all(b"\n").await.unwrap();
        nothing_arrives(&mut t).await;
        assert!(replies(&out).is_empty(), "no rejection for the parked id 2: {:?}", replies(&out));
        t.send(answer(1)).await.unwrap();
        assert_eq!(request_id(t.receive().await.unwrap()), RequestId::Number(2));
        t.send(answer(2)).await.unwrap();
        let got = replies(&out);
        assert_eq!(got.iter().filter(|v| v["id"] == 2).count(), 1, "one terminal message for id 2: {got:?}");
    }

    /// CONTRACT (R2-01): a cancellation that arrives AFTER the answer was queued, but BEFORE the writer starts it, suppresses the answer.
    /// The withdrawn answer retires its id at that point. Staged with a blocked writer: id 1 is mid-write, id 2 waits in the queue.
    #[tokio::test]
    async fn cancel_while_the_answer_waits_in_the_writer_queue_suppresses_it() {
        let open = Arc::new(AtomicBool::new(false));
        let bytes: Bytes = Arc::new(Mutex::new(Vec::new()));
        let w = Writer::spawn(Gated { open: Arc::clone(&open), bytes: Arc::clone(&bytes) }, WRITER_BUDGET).unwrap();
        let (rd, mut peer) = tokio::io::duplex(4096);
        let (mut t, sup) = transport(rd, w, Limits::DEFAULT);
        peer.write_all(&ping(1)).await.unwrap();
        peer.write_all(&ping(2)).await.unwrap();
        assert_eq!(request_id(t.receive().await.unwrap()), RequestId::Number(1));
        assert_eq!(request_id(t.receive().await.unwrap()), RequestId::Number(2));
        let first = tokio::spawn(t.send(answer(1)));
        let start = Instant::now();
        while !sup.is_writing(&RequestId::Number(1)) && start.elapsed() < Duration::from_secs(2) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let second = tokio::spawn(t.send(answer(2))); // queued behind the blocked write of id 1
        tokio::time::sleep(Duration::from_millis(100)).await;
        peer.write_all(&cancel(2)).await.unwrap();
        nothing_arrives(&mut t).await;
        open.store(true, Ordering::SeqCst);
        first.await.unwrap().unwrap();
        second.await.unwrap().unwrap();
        let lines = bytes.lock().unwrap().iter().filter(|b| **b == b'\n').count();
        assert_eq!(lines, 1, "only the answer to id 1 is written");
        assert!(!sup.is_active(&RequestId::Number(2)), "the cancelled id is retired");
    }

    /// CONTRACT (R2-01): a cancellation after the write STARTED does not stop the answer (the wire write cannot be taken back).
    #[tokio::test]
    async fn cancel_after_the_write_started_does_not_stop_that_answer() {
        let open = Arc::new(AtomicBool::new(false));
        let bytes: Bytes = Arc::new(Mutex::new(Vec::new()));
        let w = Writer::spawn(Gated { open: Arc::clone(&open), bytes: Arc::clone(&bytes) }, WRITER_BUDGET).unwrap();
        let (rd, mut peer) = tokio::io::duplex(4096);
        let (mut t, sup) = transport(rd, w, Limits::DEFAULT);
        peer.write_all(&ping(1)).await.unwrap();
        assert_eq!(request_id(t.receive().await.unwrap()), RequestId::Number(1));
        let send = tokio::spawn(t.send(answer(1)));
        let start = Instant::now();
        while !sup.is_writing(&RequestId::Number(1)) && start.elapsed() < Duration::from_secs(2) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        peer.write_all(&cancel(1)).await.unwrap(); // mid-write: R31-02 ignores it (the id stays reserved until the write is complete)
        nothing_arrives(&mut t).await;
        open.store(true, Ordering::SeqCst);
        send.await.unwrap().unwrap();
        assert_eq!(bytes.lock().unwrap().iter().filter(|b| **b == b'\n').count(), 1, "the started write completes");
        // The late cancel must not stick to a LATER request (a fresh id, S1).
        peer.write_all(&ping(2)).await.unwrap();
        assert_eq!(request_id(t.receive().await.unwrap()), RequestId::Number(2));
        t.send(answer(2)).await.unwrap();
        assert_eq!(bytes.lock().unwrap().iter().filter(|b| **b == b'\n').count(), 2, "the next request is answered");
    }
}
