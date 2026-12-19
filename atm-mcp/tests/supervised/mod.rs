//! CR-01 independent supervisor. It launches the BUILT `atm-mcp` child over real OS pipes and measures the child itself:
//! raw stdout lines with arrival times, raw stderr, the child's exit status, elapsed time and the child's memory (Windows: peak working set
//! from the process handle; elsewhere: the largest `ps` RSS sample). An OUTER limit kills the child, so a hung child fails the test instead
//! of hanging the run. The harness never reports a pass for a killed child: `Outcome::killed` is true and the tests assert on it.
//! Disposable data only: the child gets an empty temp directory as every home, data and working location.
#![allow(dead_code)]

use serde_json::{json, Value};
use std::io::{Read, Write};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

static COUNTER: AtomicU32 = AtomicU32::new(0);

pub fn exe() -> &'static str {
    env!("CARGO_BIN_EXE_atm-mcp")
}

/// What the harness does with the child's stdout.
#[derive(Clone, Copy)]
pub enum Consumer {
    /// Read every line at once.
    Normal,
    /// Read, but sleep `pause` after every 4 KiB chunk (a slow host).
    Slow { pause: Duration },
    /// Never read (a host that stopped consuming). The pipe stays open.
    Stopped,
    /// Read `bytes` bytes, then close the read end (the host went away in the middle of an answer).
    DropAfter { bytes: usize },
}

pub struct Proc {
    child: Child,
    input: Option<Sender<Vec<u8>>>,
    lines: Receiver<(Instant, String)>,
    stderr: Arc<Mutex<Vec<u8>>>,
    _held_stdout: Option<ChildStdout>,
    reader: Option<std::thread::JoinHandle<()>>,
    pub started: Instant,
    pub got: Vec<(Instant, String)>,
    root: std::path::PathBuf,
    peak_sample: u64,
}

/// What the supervisor OBSERVED about the end of the child. A kill request is not proof that the child ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Termination {
    /// The child ended by itself; its exit code is in `Outcome::code`.
    Exited,
    /// The outer limit passed, the supervisor killed the child, and the supervisor then SAW it gone.
    KilledConfirmed,
    /// The kill was requested but the child was not seen gone within the confirmation bound. Never reported as terminated.
    KillUnconfirmed,
}

impl Termination {
    pub fn from_observation(killed: bool, seen_gone: bool) -> Termination {
        match (killed, seen_gone) {
            (false, _) => Termination::Exited,
            (true, true) => Termination::KilledConfirmed,
            (true, false) => Termination::KillUnconfirmed,
        }
    }

    /// True only when the end of the child was actually observed.
    pub fn ended(self) -> bool {
        !matches!(self, Termination::KillUnconfirmed)
    }
}

/// Polls `exited` every `step` until it returns true or `limit` passes. Bounded: it never waits past `limit`. Returns whether the child
/// was seen gone.
pub fn confirm_exit(mut exited: impl FnMut() -> bool, limit: Duration, step: Duration) -> bool {
    let end = Instant::now() + limit;
    loop {
        if exited() {
            return true;
        }
        if Instant::now() >= end {
            return false;
        }
        std::thread::sleep(step);
    }
}

/// How long the supervisor waits to SEE a killed child gone.
const KILL_CONFIRM_LIMIT: Duration = Duration::from_secs(10);

pub struct Outcome {
    pub code: Option<i32>,
    pub success: bool,
    /// True when the OUTER limit had to kill the child (a failed bound, never a pass).
    pub killed: bool,
    pub termination: Termination,
    pub elapsed: Duration,
    pub peak_bytes: Option<u64>,
    pub stderr: String,
}

impl Outcome {
    /// Memory regression bound. On Windows a missing sample is a failure (the peak working set always exists); elsewhere `ps` may be absent.
    pub fn memory_within(&self, bound: u64) -> bool {
        match self.peak_bytes {
            Some(b) => b < bound,
            None => !cfg!(windows),
        }
    }
}

impl Proc {
    pub fn spawn(extra_env: &[(&str, &str)], consumer: Consumer) -> Proc {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let root = std::env::temp_dir().join(format!("atm-mcp-supervised-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&root).expect("disposable root");
        let mut cmd = Command::new(exe());
        cmd.env_clear();
        if let Some(sr) = std::env::var_os("SystemRoot") {
            cmd.env("SystemRoot", sr);
        }
        for k in ["HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "ATM_DATA_DIR", "TEMP", "TMP"] {
            cmd.env(k, &root);
        }
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        cmd.current_dir(&root).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = cmd.spawn().expect("spawn atm-mcp");
        let started = Instant::now();
        let stdout = child.stdout.take().unwrap();
        let mut stderr_pipe = child.stderr.take().unwrap();
        let mut stdin = child.stdin.take().unwrap();

        let (in_tx, in_rx) = channel::<Vec<u8>>();
        std::thread::spawn(move || {
            while let Ok(chunk) = in_rx.recv() {
                if stdin.write_all(&chunk).and_then(|()| stdin.flush()).is_err() {
                    break;
                }
            }
            // channel closed or write failed: dropping `stdin` is the EOF the child sees
        });

        let stderr = Arc::new(Mutex::new(Vec::new()));
        let err_sink = Arc::clone(&stderr);
        std::thread::spawn(move || {
            let mut buf = [0u8; 1024];
            while let Ok(n) = stderr_pipe.read(&mut buf) {
                if n == 0 {
                    break;
                }
                err_sink.lock().unwrap().extend_from_slice(&buf[..n]);
            }
        });

        let (line_tx, lines) = channel();
        let mut held = None;
        let mut reader = None;
        match consumer {
            Consumer::Stopped => held = Some(stdout),
            other => {
                let mut stdout = stdout;
                reader = Some(std::thread::spawn(move || {
                    let mut pending: Vec<u8> = Vec::new();
                    let mut chunk = [0u8; 4096];
                    let mut total = 0usize;
                    loop {
                        let n = match stdout.read(&mut chunk) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => n,
                        };
                        total += n;
                        pending.extend_from_slice(&chunk[..n]);
                        while let Some(i) = pending.iter().position(|b| *b == b'\n') {
                            let line: Vec<u8> = pending.drain(..=i).collect();
                            let text = String::from_utf8_lossy(&line).trim_end_matches(['\n', '\r']).to_string();
                            if line_tx.send((Instant::now(), text)).is_err() {
                                return;
                            }
                        }
                        match other {
                            Consumer::Slow { pause } => std::thread::sleep(pause),
                            Consumer::DropAfter { bytes } if total >= bytes => return,
                            _ => {}
                        }
                    }
                }));
            }
        }
        Proc { child, input: Some(in_tx), lines, stderr, _held_stdout: held, reader, started, got: Vec::new(), root, peak_sample: 0 }
    }

    pub fn send(&self, text: &str) {
        if let Some(tx) = &self.input {
            let mut b = text.as_bytes().to_vec();
            if !b.ends_with(b"\n") {
                b.push(b'\n');
            }
            let _ = tx.send(b);
        }
    }

    pub fn send_raw(&self, bytes: Vec<u8>) {
        if let Some(tx) = &self.input {
            let _ = tx.send(bytes);
        }
    }

    pub fn close_stdin(&mut self) {
        self.input = None;
    }

    fn drain(&mut self) {
        while let Ok(item) = self.lines.try_recv() {
            self.got.push(item);
        }
    }

    /// Waits until `count` stdout lines have arrived or `limit` passes. Returns whether they arrived.
    pub fn wait_lines(&mut self, count: usize, limit: Duration) -> bool {
        let end = Instant::now() + limit;
        loop {
            self.drain();
            if self.got.len() >= count {
                return true;
            }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            if let Ok(item) = self.lines.recv_timeout(left.min(Duration::from_millis(20))) {
                self.got.push(item);
            }
        }
    }

    pub fn responses(&mut self) -> Vec<Value> {
        self.drain();
        self.got.iter().map(|(_, l)| serde_json::from_str(l).unwrap_or_else(|_| panic!("stdout line is not JSON: {l:?}"))).collect()
    }

    /// Number of stdout lines that answer `id`.
    pub fn answers_for(&mut self, id: i64) -> usize {
        self.responses().iter().filter(|v| v["id"] == json!(id)).count()
    }

    fn sample_memory(&mut self) {
        if let Some(b) = child_memory(&self.child) {
            self.peak_sample = self.peak_sample.max(b);
        }
    }

    /// Waits for the child to exit within `limit`. At the limit the OUTER supervisor kills it and reports `killed`.
    pub fn finish(mut self, limit: Duration) -> (Outcome, Vec<Value>, Vec<(Instant, String)>) {
        let end = Instant::now() + limit;
        let mut killed = false;
        let mut seen_gone = true;
        let mut last_sample = Instant::now() - Duration::from_secs(1);
        let status = loop {
            if last_sample.elapsed() >= Duration::from_millis(100) {
                self.sample_memory();
                last_sample = Instant::now();
            }
            match self.child.try_wait() {
                Ok(Some(s)) => break Some(s),
                Ok(None) => {}
                Err(e) => panic!("supervisor cannot observe the child: {e}"),
            }
            if Instant::now() >= end {
                killed = true;
                let _ = self.child.kill();
                // Bounded: a kill request is not proof. The child counts as ended only when it is SEEN gone.
                let child = &mut self.child;
                let gone = confirm_exit(|| matches!(child.try_wait(), Ok(Some(_))), KILL_CONFIRM_LIMIT, Duration::from_millis(20));
                seen_gone = gone;
                break if gone { self.child.try_wait().ok().flatten() } else { None };
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        let elapsed = self.started.elapsed();
        self.sample_memory();
        // The child is gone, so its stdout pipe reaches EOF: wait for the reader thread (bounded) so no line is missed.
        if let Some(handle) = self.reader.take() {
            let join_end = Instant::now() + Duration::from_secs(5);
            while !handle.is_finished() && Instant::now() < join_end {
                std::thread::sleep(Duration::from_millis(10));
            }
            if handle.is_finished() {
                let _ = handle.join();
            }
        }
        self.drain();
        let stderr = String::from_utf8_lossy(&self.stderr.lock().unwrap()).into_owned();
        let parsed: Vec<Value> = self.got.iter().filter_map(|(_, l)| serde_json::from_str(l).ok()).collect();
        let out = Outcome {
            code: status.and_then(|s| s.code()),
            success: status.map(|s| s.success()).unwrap_or(false),
            killed,
            termination: Termination::from_observation(killed, seen_gone),
            elapsed,
            peak_bytes: if self.peak_sample > 0 { Some(self.peak_sample) } else { None },
            stderr,
        };
        let raw = std::mem::take(&mut self.got);
        let _ = std::fs::remove_dir_all(&self.root);
        (out, parsed, raw)
    }
}

impl Drop for Proc {
    fn drop(&mut self) {
        let _ = self.child.kill();
        // Bounded: never block the test run on a child that does not go away.
        let child = &mut self.child;
        let _ = confirm_exit(|| matches!(child.try_wait(), Ok(Some(_))), Duration::from_secs(5), Duration::from_millis(20));
    }
}

// ---- memory of the CHILD ------------------------------------------------------------------------------------------------------------

#[cfg(windows)]
fn child_memory(child: &Child) -> Option<u64> {
    use std::os::windows::io::AsRawHandle;
    #[repr(C)]
    struct Counters {
        cb: u32,
        page_faults: u32,
        peak_working_set: usize,
        working_set: usize,
        rest: [usize; 6],
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn K32GetProcessMemoryInfo(process: *mut std::ffi::c_void, counters: *mut Counters, cb: u32) -> i32;
    }
    let mut c = Counters { cb: std::mem::size_of::<Counters>() as u32, page_faults: 0, peak_working_set: 0, working_set: 0, rest: [0; 6] };
    // SAFETY: `child` owns a live process handle; `c` is a correctly sized, writable output structure.
    let ok = unsafe { K32GetProcessMemoryInfo(child.as_raw_handle() as *mut _, &mut c, c.cb) };
    (ok != 0).then_some(c.peak_working_set as u64)
}

#[cfg(not(windows))]
fn child_memory(child: &Child) -> Option<u64> {
    let out = Command::new("ps").args(["-o", "rss=", "-p", &child.id().to_string()]).output().ok()?;
    String::from_utf8_lossy(&out.stdout).trim().parse::<u64>().ok().map(|kb| kb * 1024)
}

// ---- request builders (modern era: no initialize needed) ----------------------------------------------------------------------------

pub fn meta() -> Value {
    json!({"io.modelcontextprotocol/protocolVersion": "2026-07-28", "io.modelcontextprotocol/clientCapabilities": {},
        "io.modelcontextprotocol/clientInfo": {"name": "atm-mcp-supervised", "version": "0"}})
}

pub fn request(id: i64, method: &str, mut params: Value) -> String {
    params["_meta"] = meta();
    json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}).to_string()
}

pub fn call(id: i64, name: &str, args: Value) -> String {
    request(id, "tools/call", json!({"name": name, "arguments": args}))
}

/// One catalog `get` answer (inline, fast).
pub fn get(id: i64) -> String {
    call(id, "atm_catalog_get_v1", json!({"id": "gitleaks"}))
}

/// `tools/list`: about 28 KB, larger than any default pipe buffer.
pub fn list(id: i64) -> String {
    request(id, "tools/list", json!({}))
}

/// A native read (the checkpoint reader). No snapshot exists in the disposable root, so the read ends `NOT_ASSESSED`.
pub fn native(id: i64) -> String {
    call(id, "atm_checkpoint_summary_v2", json!({"commitSha": "0123456789abcdef0123456789abcdef01234567", "runId": 77, "runAttempt": 3}))
}

pub fn notification(method: &str, request_id: i64) -> String {
    json!({"jsonrpc": "2.0", "method": method, "params": {"requestId": request_id}}).to_string()
}

pub fn report(name: &str, out: &Outcome, extra: &str) {
    let mb = out.peak_bytes.map(|b| format!("{:.1} MiB", b as f64 / 1_048_576.0)).unwrap_or_else(|| "n/a".into());
    println!(
        "MEASURE {name}: exit={:?} killed={} elapsed={:.2}s peak_memory={mb} {extra}",
        out.code,
        out.killed,
        out.elapsed.as_secs_f64()
    );
}
