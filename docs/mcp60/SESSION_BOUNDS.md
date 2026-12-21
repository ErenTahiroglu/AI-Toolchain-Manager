# atm-mcp session bounds: deadlines, cancellation, exit evidence (CR-01)

Status: author documentation, 2026-12-19. Author-tested on Windows x64. Not independently accepted. The macOS run is pending hosted CI.

Source of truth: `atm-mcp/src/supervisor.rs` (watchdog bounds), `atm-mcp/src/guard.rs` (admission, cancellation, write deadline),
`atm-mcp/src/server.rs` (native read deadline), `atm-mcp/src/writer.rs` (the one stdout writer). Tests: `atm-mcp/tests/session_process.rs`,
`atm-mcp/tests/session_delay.rs` (needs the non-default feature `supervised-tests`) and the unit tests in `guard.rs`.

## 1. The deadlines

| Name | Value | Counted from | When it passes | Layer |
|---|---|---|---|---|
| Native read deadline | 10 s | the request is handed to a worker | the request is answered `ATM_INTERNAL`; the worker keeps running | server (answer only) |
| Write deadline | 5 s | the START of one stdout write, not queue time | the session is terminal; no more bytes are written | guard |
| Close deadline | 2 s | the close marker is queued | `close` returns an error | guard |
| Watchdog: admission | 20 s | the request was admitted | the process ends with exit code 3 | supervisor |
| Watchdog: worker | 30 s | a native worker started | the process ends with exit code 3 | supervisor |
| Watchdog: write | 5 s + 1 s grace | the start of one write | the process ends with exit code 3 | supervisor |
| Watchdog: shutdown | 8 s | EOF or a terminal error was seen | the process ends with exit code 3 | supervisor |

Limits that are counts, not times: 8 active requests, at most 8 parked requests (read while the table is full), 2 native workers (3 blocking
threads: 1 for stdin, 2 for native reads), and a writer byte budget of `8 x 65,836 + 16 KiB`.

## 2. How they interact

- Order for one stuck native read: 10 s answer `ATM_INTERNAL` (the request retires and its admission slot is freed), then 30 s the worker
  watchdog ends the process. The process ends even though the request was answered. This is deliberate: the stuck thread still holds a permit,
  and a process that cannot free it is not allowed to keep running.
- An admitted request that never gets an answer (an SDK handler that panics or drops its reply) keeps its slot. At 20 s the admission watchdog
  ends the process. There is no silent slot release.
- A host that reads slowly but steadily is not penalised: the write deadline counts from the start of each write, so queue time does not
  count against it. A host that stops reading ends the session at 5 s (exit 1 from the guard) or 6 s (exit 3 from the watchdog).
- EOF while the table is full: the guard watches stdin for EOF without consuming it. The shutdown clock starts when EOF is seen.
- Combined pressure (tests): cancellation while the table is full; cancellation of a stuck native read; EOF under backpressure; a stopped
  consumer; a host that closes stdout during an answer. Each ends with exactly one outcome that the supervisor measured.

## 3. Cancellation (MCP 2025-06-18, 2025-11-25, 2026-07-28)

All three versions say that a receiver SHOULD stop processing, free resources and NOT answer a cancelled request. They also say that a
receiver MAY ignore a cancel for an unknown request, a finished request, or a request that cannot be cancelled, and that `initialize` MUST
NOT be cancelled. 2025-11-25 adds that task-augmented requests use `tasks/cancel`; ATM advertises no tasks.

| Case | What `atm-mcp` does |
|---|---|
| Cancel for a request that waits for a slot | removed silently; no wire response |
| Cancel for an admitted request | its answer is retired internally and NOT written; the slot and any worker stay charged until the work really returns |
| Cancel for a native read that already runs | the read cannot be interrupted (MAY ignore); the permit is held until it returns; the answer is suppressed |
| Cancel for an unknown or finished id | ignored; the mark never sticks to a later use of the id |
| Cancel naming the `initialize` request | ignored (MUST NOT be cancelled) |
| Duplicate `initialized`, progress, roots, unknown notifications | dropped; the first `initialized` is forwarded |
| Request id reused while still active | the second request is dropped; the first keeps its one answer |

Internal accounting and the wire are separate: every admitted request is retired exactly once; a cancelled request produces zero wire bytes.
There is no deliberate deviation from the cancellation text left.

## 4. What counts as process-exit evidence

The independent supervisor in `tests/supervised/mod.rs` spawns the real binary over real pipes and records one of these, never a guess:

1. **Application exit**: the child ended by itself; the supervisor records the exit code (0 clean, 1 error or failed write, 2 bad catalog, 3 watchdog).
2. **Supervisor timeout then kill, confirmed**: the outer limit passed, the supervisor killed the child, and `wait` then returned.
   The result is marked `killed`, and a test that sees `killed` fails.
3. **Kill attempted, not confirmed**: the kill was issued but `wait` did not return within the bound. This is recorded as unconfirmed.
   It is never reported as "terminated".

A kill request is not proof of termination. A blocked kernel operation can keep a process alive after a kill request.

## 5. Honest limits

- A blocked operating-system call is not cancelled. The watchdog ends the whole process instead (`process::exit(3)`).
- On Windows, teardown behind a thread that is stuck in an uninterruptible call can stall. The host must also be able to end the child.
- While all 8 slots are open the guard does not consume stdin, so it also does not see data; it only watches for EOF. The 20 s admission
  watchdog bounds that case.
- No universal hard-shutdown guarantee is claimed. macOS results come only from hosted CI.

## 6. Future write-capable operations (not authorized)

None of this section is implemented. The read-only rules above are NOT the model for a future install or remove.

- A cancel is a request, not a rollback. A write operation needs defined safe cancellation points, a commit boundary before which a cancel
  rolls back and after which it is refused or recorded, and a recovery path for a process that ends between two steps.
- "Answer suppressed" is not acceptable for a write: a person must always learn the final state (completed, rolled back, or uncertain).
- The authorization model (D0, D1, D2) is separate from cancellation and is defined in the security-policy phase. A cancel never grants,
  widens or consumes an authorization.
