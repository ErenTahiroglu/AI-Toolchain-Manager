//! Wire guard: a thin `rmcp::transport::Transport` shim for the two Phase 0 review caveats.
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
//!   4. sends through the SDK's own `AsyncRwTransport` writer (its codec produces one compact line per message).
//!
//! It does not implement JSON-RPC semantics. Rejections are answered with a fixed `-32600` error that carries the request id when the frame
//! has exactly one readable `id`; otherwise the frame is dropped (the same behavior as the SDK for unreadable input).
//!
//! SESSION BOUNDS (RT-04). rmcp 3.9.0 spawns one handler task and one response-send task per request without a session cap, and its
//! cancellation table is keyed by request id (a second request with an active id replaces the first entry). This shim bounds that from
//! the outside:
//!   5. ADMISSION: at most `Limits::max_in_flight` requests are handed to the SDK at a time. While the limit is reached, stdin is NOT read
//!      (the OS pipe applies back-pressure to the client). A slot is released when the response or error for its id has been written, or
//!      after `Limits::slot_ttl` (rmcp drops the response of a request a legacy peer cancelled, so a slot must not wait for it forever).
//!   6. ACTIVE IDS: a request whose id is still active is dropped without an answer, so every id gets exactly one answer, from the first
//!      request.
//!   7. WRITES: every write (responses and rejection replies) must finish within `Limits::write_deadline`. A write that does not finish
//!      (stdout not read) fails and ends the session: `receive` then reports the end of input, rmcp drains for at most 5 s, and `close`
//!      is bounded by `Limits::close_deadline`. So memory is bounded by `max_in_flight` handlers and answers, and shutdown by about
//!      `write_deadline + 5 s + close_deadline`.

use rmcp::model::{ErrorData, JsonRpcMessage, RequestId};
use rmcp::service::{RxJsonRpcMessage, TxJsonRpcMessage};
use rmcp::transport::{async_rw::AsyncRwTransport, Transport};
use rmcp::RoleServer;
use serde::de::{DeserializeSeed, Error as _, MapAccess, SeqAccess, Visitor};
use serde::Deserialize;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, BufReader};
use tokio::sync::Notify;

/// Largest accepted frame (one JSON-RPC line), in bytes. Tool arguments are separately limited to 1 KiB.
pub const MAX_FRAME_BYTES: usize = 16 * 1024;
/// Deepest accepted JSON nesting (serde_json's own limit is 128).
pub const MAX_DEPTH: usize = 32;

/// RT-04 session bounds (see the module text).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub max_in_flight: usize,
    pub write_deadline: Duration,
    pub slot_ttl: Duration,
    pub close_deadline: Duration,
}

impl Limits {
    /// Production values. A tool answer takes milliseconds; 8 parallel requests are far more than a host needs.
    pub const DEFAULT: Limits = Limits {
        max_in_flight: 8,
        write_deadline: Duration::from_secs(5),
        slot_ttl: Duration::from_secs(30),
        close_deadline: Duration::from_secs(2),
    };
}

/// Shared between `receive` and the `'static` send futures.
struct Session {
    limits: Limits,
    /// Admitted request ids and their admission time.
    active: Mutex<HashMap<RequestId, Instant>>,
    freed: Notify,
    writer_dead: AtomicBool,
}

impl Session {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<RequestId, Instant>> {
        // A poisoned lock only means another thread panicked while holding it; the map itself stays usable (and panics abort anyway).
        self.active.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Drops expired slots. `None` when a slot is free; otherwise how long until the oldest slot expires.
    fn wait_for_slot(&self) -> Option<Duration> {
        let now = Instant::now();
        let mut active = self.lock();
        active.retain(|_, admitted| now.duration_since(*admitted) < self.limits.slot_ttl);
        if active.len() < self.limits.max_in_flight {
            return None;
        }
        let oldest = active.values().min().copied().unwrap_or(now);
        Some(self.limits.slot_ttl.saturating_sub(now.duration_since(oldest)).max(Duration::from_millis(1)))
    }

    /// False when the id is already active (the request is then dropped).
    fn admit(&self, id: &RequestId) -> bool {
        let mut active = self.lock();
        if active.contains_key(id) {
            return false;
        }
        active.insert(id.clone(), Instant::now());
        true
    }

    fn release(&self, id: &RequestId) {
        self.lock().remove(id);
        self.freed.notify_one();
    }

    fn writer_failed(&self) {
        self.writer_dead.store(true, Ordering::SeqCst);
        self.freed.notify_one();
    }

    fn is_dead(&self) -> bool {
        self.writer_dead.load(Ordering::SeqCst)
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

pub struct GuardedTransport<R: AsyncRead, W: AsyncWrite> {
    read: BufReader<R>,
    line: Vec<u8>,
    discarding: bool,
    pending: VecDeque<TxJsonRpcMessage<RoleServer>>,
    inflight: Option<SendFuture>,
    out: AsyncRwTransport<RoleServer, tokio::io::Empty, W>,
    session: Arc<Session>,
}

impl<R, W> GuardedTransport<R, W>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send + 'static,
{
    pub fn new(read: R, write: W) -> Self {
        Self::with_limits(read, write, Limits::DEFAULT)
    }

    /// Tests use short limits; production uses [`Limits::DEFAULT`] through [`GuardedTransport::new`].
    pub fn with_limits(read: R, write: W, limits: Limits) -> Self {
        Self {
            read: BufReader::new(read),
            line: Vec::new(),
            discarding: false,
            pending: VecDeque::new(),
            inflight: None,
            out: AsyncRwTransport::new(tokio::io::empty(), write),
            session: Arc::new(Session {
                limits,
                active: Mutex::new(HashMap::new()),
                freed: Notify::new(),
                writer_dead: AtomicBool::new(false),
            }),
        }
    }

    /// One bounded write. `release` frees the slot of the answered id (only for answers to admitted requests, never for the guard's own
    /// rejection replies, whose id may equal an active one). A write past the deadline, or a failed write, ends the session.
    fn bounded_send(
        &mut self,
        item: TxJsonRpcMessage<RoleServer>,
        release: bool,
    ) -> impl std::future::Future<Output = std::io::Result<()>> + Send + 'static {
        let id = if release { answered_id(&item) } else { None };
        let session = Arc::clone(&self.session);
        // rmcp's `send` returns a `'static` future, but as a trait method its opaque type still names the `&mut self` lifetime. Boxing it
        // as `dyn Future + 'static` erases that name, so this function can promise `'static` (edition 2021 capture rules).
        let write: std::pin::Pin<Box<dyn std::future::Future<Output = std::io::Result<()>> + Send + 'static>> =
            Box::pin(self.out.send(item));
        async move {
            // After a failed or late write the session is over: nothing more is written (rmcp still drains answers through `send`).
            if session.is_dead() {
                return Err(std::io::Error::new(std::io::ErrorKind::BrokenPipe, "atm-mcp: session ended"));
            }
            let result = match tokio::time::timeout(session.limits.write_deadline, write).await {
                Ok(result) => result,
                Err(_) => Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "atm-mcp: stdout write deadline passed")),
            };
            if result.is_err() {
                session.writer_failed();
            }
            if let Some(id) = id {
                session.release(&id);
            }
            result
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
}

impl<R, W> Transport<RoleServer> for GuardedTransport<R, W>
where
    R: AsyncRead + Unpin + Send,
    W: AsyncWrite + Unpin + Send + 'static,
{
    type Error = std::io::Error;

    fn send(&mut self, item: TxJsonRpcMessage<RoleServer>) -> impl std::future::Future<Output = Result<(), Self::Error>> + Send + 'static {
        self.bounded_send(item, true)
    }

    async fn receive(&mut self) -> Option<RxJsonRpcMessage<RoleServer>> {
        loop {
            // RT-04: a write that missed its deadline ends the session.
            if self.session.is_dead() {
                return None;
            }
            // Rejection replies first. A reply is popped ONCE, turned into a send future that lives in `self.inflight`, and driven to
            // completion here. If `receive` is cancelled while that future is pending, the future stays stored and the next call resumes it
            // (the writer's partial-write state is inside the future). It is cleared in the same poll in which it completes.
            if self.inflight.is_none() {
                if let Some(reply) = self.pending.pop_front() {
                    self.inflight = Some(Box::pin(self.bounded_send(reply, false)));
                }
            }
            if let Some(fut) = self.inflight.as_mut() {
                let sent = fut.await;
                self.inflight = None;
                if sent.is_err() {
                    return None;
                }
                continue;
            }
            // RT-04 admission: while every slot is taken, stdin is not read. Cancel-safe: nothing is consumed while waiting.
            if let Some(wait) = self.session.wait_for_slot() {
                let _ = tokio::time::timeout(wait, self.session.freed.notified()).await;
                continue;
            }
            match self.read_frame().await {
                Err(_) | Ok(Some(false)) => return None,
                Ok(None) => continue, // oversized frame dropped
                Ok(Some(true)) => {}
            }
            let frame = trim_frame(&self.line).to_vec();
            self.line.clear();
            if frame.is_empty() {
                continue;
            }
            if let Err(_reason) = check_frame(&frame) {
                if let Some(id) = readable_id(&frame) {
                    self.pending
                        .push_back(TxJsonRpcMessage::<RoleServer>::error(ErrorData::invalid_request("Invalid request", None), Some(id)));
                }
                continue;
            }
            match serde_json::from_slice::<RxJsonRpcMessage<RoleServer>>(&frame) {
                // A JSON-RPC response or error from the client answers nothing (this server sends no requests): dropped.
                Ok(JsonRpcMessage::Response(_)) | Ok(JsonRpcMessage::Error(_)) => continue,
                // RT-04: a request with an id that is still active is dropped; the first request keeps its one answer.
                Ok(JsonRpcMessage::Request(request)) => {
                    if self.session.admit(&request.id) {
                        return Some(JsonRpcMessage::Request(request));
                    }
                    continue;
                }
                Ok(message) => return Some(message),
                Err(_) => {
                    if let Some(id) = readable_id(&frame) {
                        self.pending.push_back(TxJsonRpcMessage::<RoleServer>::error(
                            ErrorData::invalid_request("Invalid request", None),
                            Some(id),
                        ));
                    }
                }
            }
        }
    }

    /// RT-04: bounded; a stdout that is not read cannot hold the process at shutdown.
    async fn close(&mut self) -> Result<(), Self::Error> {
        match tokio::time::timeout(self.session.limits.close_deadline, self.out.close()).await {
            Ok(result) => result,
            Err(_) => Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "atm-mcp: close deadline passed")),
        }
    }
}

#[cfg(test)]
mod tests {
    //! Each test states the pass/reject contract it covers. NOT_RUN: nothing here has been compiled or executed.
    use super::*;
    use std::io;
    use std::pin::Pin;
    use std::sync::{Arc, Mutex};
    use std::task::{Context, Poll};
    use std::time::Duration;
    use tokio::io::{AsyncWrite, AsyncWriteExt};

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

    /// A writer that accepts at most 3 bytes per call and answers every other call with Pending (after waking itself).
    struct Throttled {
        out: Arc<Mutex<Vec<u8>>>,
        flip: bool,
    }

    impl AsyncWrite for Throttled {
        fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, data: &[u8]) -> Poll<io::Result<usize>> {
            self.flip = !self.flip;
            if self.flip {
                cx.waker().wake_by_ref();
                return Poll::Pending;
            }
            let n = data.len().min(3);
            self.out.lock().unwrap().extend_from_slice(&data[..n]);
            Poll::Ready(Ok(n))
        }
        fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }
        fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }
    }

    const DUP_PING: &[u8] = br#"{"jsonrpc":"2.0","id":5,"method":"ping","method":"ping"}"#;
    const GOOD_PING: &[u8] = br#"{"jsonrpc":"2.0","id":6,"method":"ping"}"#;

    fn replies(out: &Arc<Mutex<Vec<u8>>>) -> Vec<serde_json::Value> {
        let text = String::from_utf8(out.lock().unwrap().clone()).expect("utf8 output");
        text.lines().map(|l| serde_json::from_str(l).expect("each output line is JSON")).collect()
    }

    /// CONTRACT: one rejected frame produces exactly ONE reply line, even when `receive` is cancelled many times while the reply is being
    /// written and the writer accepts 3 bytes at a time. (With the earlier design, a cancelled send could be encoded twice.)
    #[tokio::test]
    async fn rejected_frame_reply_is_written_exactly_once_under_cancellation_and_short_writes() {
        let out = Arc::new(Mutex::new(Vec::new()));
        let (rd, mut peer) = tokio::io::duplex(4096);
        let mut t = GuardedTransport::new(rd, Throttled { out: out.clone(), flip: false });
        peer.write_all(DUP_PING).await.unwrap();
        peer.write_all(b"\n").await.unwrap();
        for _ in 0..600 {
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
        let out = Arc::new(Mutex::new(Vec::new()));
        let (rd, mut peer) = tokio::io::duplex(4096);
        let mut t = GuardedTransport::new(rd, Throttled { out: out.clone(), flip: false });
        peer.write_all(DUP_PING).await.unwrap();
        peer.write_all(b"\n").await.unwrap();
        peer.write_all(GOOD_PING).await.unwrap();
        peer.write_all(b"\n").await.unwrap();
        let message = t.receive().await.expect("the valid frame is delivered");
        assert!(matches!(message, JsonRpcMessage::Request(_)));
        let lines = replies(&out);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0]["id"], 5);
    }

    /// CONTRACT: when stdin reaches EOF right after a rejected frame, the reply is flushed BEFORE `receive` reports the end.
    #[tokio::test]
    async fn eof_right_after_a_rejected_frame_still_flushes_its_reply() {
        let out = Arc::new(Mutex::new(Vec::new()));
        let (rd, mut peer) = tokio::io::duplex(4096);
        let mut t = GuardedTransport::new(rd, Throttled { out: out.clone(), flip: false });
        peer.write_all(DUP_PING).await.unwrap();
        peer.write_all(b"\n").await.unwrap();
        drop(peer);
        assert!(t.receive().await.is_none());
        let lines = replies(&out);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0]["id"], 5);
    }

    /// CONTRACT: an unfinished frame (no newline) at EOF is dropped without a reply and without a hang.
    #[tokio::test]
    async fn unfinished_frame_at_eof_is_dropped_silently() {
        let out = Arc::new(Mutex::new(Vec::new()));
        let (rd, mut peer) = tokio::io::duplex(4096);
        let mut t = GuardedTransport::new(rd, Throttled { out: out.clone(), flip: false });
        peer.write_all(GOOD_PING).await.unwrap(); // no newline
        drop(peer);
        assert!(t.receive().await.is_none());
        assert!(replies(&out).is_empty());
    }

    /// CONTRACT: a frame over the cap is dropped without a reply and the next frame is still read (the stream stays in sync).
    #[tokio::test]
    async fn oversized_frame_is_dropped_and_the_next_frame_is_delivered() {
        let out = Arc::new(Mutex::new(Vec::new()));
        let (rd, mut peer) = tokio::io::duplex(64 * 1024);
        let mut t = GuardedTransport::new(rd, Throttled { out: out.clone(), flip: false });
        let big = vec![b'x'; MAX_FRAME_BYTES + 1000];
        peer.write_all(&big).await.unwrap();
        peer.write_all(b"\n").await.unwrap();
        peer.write_all(GOOD_PING).await.unwrap();
        peer.write_all(b"\n").await.unwrap();
        let message = t.receive().await.expect("the frame after the oversized one is delivered");
        assert!(matches!(message, JsonRpcMessage::Request(_)));
        assert!(replies(&out).is_empty());
    }

    // ---- RT-04: session bounds ---------------------------------------------------------------------------------------------------------

    fn ping(id: i64) -> Vec<u8> {
        format!("{{\"jsonrpc\":\"2.0\",\"id\":{id},\"method\":\"ping\"}}\n").into_bytes()
    }

    fn answer(id: i64) -> TxJsonRpcMessage<RoleServer> {
        TxJsonRpcMessage::<RoleServer>::error(ErrorData::invalid_request("answer", None), Some(RequestId::Number(id)))
    }

    fn short(max_in_flight: usize) -> Limits {
        Limits {
            max_in_flight,
            write_deadline: Duration::from_millis(200),
            slot_ttl: Duration::from_secs(30),
            close_deadline: Duration::from_millis(200),
        }
    }

    fn request_id(message: RxJsonRpcMessage<RoleServer>) -> RequestId {
        match message {
            JsonRpcMessage::Request(r) => r.id,
            _ => panic!("expected a request"),
        }
    }

    /// A writer that never accepts a byte (a client that does not read stdout).
    struct Stuck;

    impl AsyncWrite for Stuck {
        fn poll_write(self: Pin<&mut Self>, _cx: &mut Context<'_>, _data: &[u8]) -> Poll<io::Result<usize>> {
            Poll::Pending
        }
        fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Pending
        }
        fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Pending
        }
    }

    /// CONTRACT (RT-04): at most `max_in_flight` requests are handed over; the next one waits (stdin is not read) until an answer for an
    /// admitted id has been written.
    #[tokio::test]
    async fn rt04_admission_waits_for_a_free_slot() {
        let out = Arc::new(Mutex::new(Vec::new()));
        let (rd, mut peer) = tokio::io::duplex(4096);
        let mut t = GuardedTransport::with_limits(rd, Throttled { out: out.clone(), flip: false }, short(2));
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

    /// CONTRACT (RT-04): a request whose id is still active is dropped without an answer; after the answer the id can be used again.
    #[tokio::test]
    async fn rt04_a_request_with_an_active_id_is_dropped() {
        let out = Arc::new(Mutex::new(Vec::new()));
        let (rd, mut peer) = tokio::io::duplex(4096);
        let mut t = GuardedTransport::with_limits(rd, Throttled { out: out.clone(), flip: false }, short(8));
        peer.write_all(&ping(7)).await.unwrap();
        peer.write_all(&ping(7)).await.unwrap();
        peer.write_all(&ping(8)).await.unwrap();
        assert_eq!(request_id(t.receive().await.unwrap()), RequestId::Number(7));
        assert_eq!(request_id(t.receive().await.unwrap()), RequestId::Number(8), "the second request with id 7 was dropped");
        assert!(replies(&out).is_empty(), "the dropped request gets no answer of its own");
        t.send(answer(7)).await.unwrap();
        peer.write_all(&ping(7)).await.unwrap();
        assert_eq!(request_id(t.receive().await.unwrap()), RequestId::Number(7), "the id is free again after its answer");
    }

    /// CONTRACT (RT-04): a slot whose answer never comes is freed after `slot_ttl`.
    #[tokio::test]
    async fn rt04_an_unanswered_slot_expires() {
        let out = Arc::new(Mutex::new(Vec::new()));
        let (rd, mut peer) = tokio::io::duplex(4096);
        let limits = Limits { slot_ttl: Duration::from_millis(300), ..short(1) };
        let mut t = GuardedTransport::with_limits(rd, Throttled { out: out.clone(), flip: false }, limits);
        peer.write_all(&ping(1)).await.unwrap();
        peer.write_all(&ping(2)).await.unwrap();
        assert_eq!(request_id(t.receive().await.unwrap()), RequestId::Number(1));
        let second = tokio::time::timeout(Duration::from_secs(3), t.receive()).await.expect("the slot expired").unwrap();
        assert_eq!(request_id(second), RequestId::Number(2));
    }

    /// CONTRACT (RT-04): a write that does not finish within `write_deadline` fails, ends the session (`receive` reports the end and later
    /// writes are refused), and `close` returns within `close_deadline` although the writer is still blocked.
    #[tokio::test]
    async fn rt04_a_stdout_that_is_not_read_ends_the_session_in_bounded_time() {
        let (rd, mut peer) = tokio::io::duplex(4096);
        let mut t = GuardedTransport::with_limits(rd, Stuck, short(8));
        peer.write_all(&ping(1)).await.unwrap();
        assert_eq!(request_id(t.receive().await.unwrap()), RequestId::Number(1));
        let started = std::time::Instant::now();
        let sent = tokio::time::timeout(Duration::from_secs(3), t.send(answer(1))).await.expect("the write deadline applies");
        assert!(sent.is_err());
        peer.write_all(&ping(2)).await.unwrap();
        assert!(tokio::time::timeout(Duration::from_secs(1), t.receive()).await.expect("no hang").is_none());
        assert!(tokio::time::timeout(Duration::from_secs(1), t.send(answer(2))).await.expect("no hang").is_err());
        assert!(tokio::time::timeout(Duration::from_secs(3), t.close()).await.is_ok(), "close is bounded");
        assert!(started.elapsed() < Duration::from_secs(3));
    }

    /// CONTRACT (RT-04): a rejection reply that cannot be written also ends the session instead of blocking `receive` forever.
    #[tokio::test]
    async fn rt04_a_rejection_reply_to_a_stuck_stdout_ends_the_session() {
        let (rd, mut peer) = tokio::io::duplex(4096);
        let mut t = GuardedTransport::with_limits(rd, Stuck, short(8));
        peer.write_all(DUP_PING).await.unwrap();
        peer.write_all(b"\n").await.unwrap();
        assert!(tokio::time::timeout(Duration::from_secs(3), t.receive()).await.expect("no hang").is_none());
    }
}
