#![deny(clippy::print_stdout, clippy::print_stderr, clippy::dbg_macro)]
//! atm-mcp: read-only stdio MCP server prototype. stdout carries ONLY protocol messages (one JSON-RPC message per line).
//! Logging, if any, is a fixed text on stderr with no paths and no caller data.
//!
//! CR-01 process model: one `Writer` thread owns stdout, one watchdog thread (independent of the runtime) ends the process when a
//! session bound is passed, and native file reads run on the blocking pool (`BLOCKING_THREADS` = stdin + native permits).

use atm_mcp::supervisor::{spawn_watchdog, Bounds, Supervisor, BLOCKING_THREADS};
use atm_mcp::writer::Writer;
use atm_mcp::{guard::GuardedTransport, guard::WRITER_BUDGET, server::AtmMcp};
use rmcp::ServiceExt;
use std::io::Write;

fn fixed_stderr(text: &str) {
    let _ = writeln!(std::io::stderr(), "{text}");
}

fn main() {
    std::panic::set_hook(Box::new(|_| fixed_stderr("atm-mcp: internal error")));
    if atm_mcp::catalog::catalog().is_err() {
        fixed_stderr("atm-mcp: embedded catalog data invalid");
        std::process::exit(2);
    }
    let runtime = match tokio::runtime::Builder::new_current_thread().enable_time().max_blocking_threads(BLOCKING_THREADS).build() {
        Ok(rt) => rt,
        Err(_) => {
            fixed_stderr("atm-mcp: runtime start failed");
            std::process::exit(1);
        }
    };
    let bounds = Bounds::DEFAULT;
    #[cfg(feature = "supervised-tests")]
    let bounds = atm_mcp::test_hooks::bounds(bounds);
    let sup = Supervisor::new(bounds);
    // The watchdog ends the process FIRST; the fixed stderr line is written by a helper thread so a stderr nobody reads cannot hold the exit.
    #[cfg(feature = "supervised-tests")]
    let watchdog_fails = atm_mcp::test_hooks::watchdog_start_fails();
    #[cfg(not(feature = "supervised-tests"))]
    let watchdog_fails = false;
    // R2-02: without the watchdog there is no independent deadline, so the server does not serve. One fixed line, exit code 1.
    let watchdog = if watchdog_fails {
        Err(std::io::Error::other("watchdog start refused"))
    } else {
        spawn_watchdog(std::sync::Arc::clone(&sup), |_reason| {
            let _ = std::thread::Builder::new().spawn(|| fixed_stderr("atm-mcp: session bound passed"));
            std::thread::sleep(std::time::Duration::from_millis(100));
            std::process::exit(3);
        })
    };
    if watchdog.is_err() {
        fixed_stderr("atm-mcp: watchdog start failed");
        std::process::exit(1);
    }
    let code = runtime.block_on({
        let sup = std::sync::Arc::clone(&sup);
        async move {
            // S5: a writer that cannot start ends the process before any request is read. One fixed line, exit code 1, no protocol byte.
            #[cfg(feature = "supervised-tests")]
            let writer_fails = atm_mcp::test_hooks::writer_start_fails();
            #[cfg(not(feature = "supervised-tests"))]
            let writer_fails = false;
            let writer = if writer_fails {
                Err(std::io::Error::other("writer start refused"))
            } else {
                Writer::spawn(std::io::stdout(), WRITER_BUDGET)
            };
            let Ok(writer) = writer else {
                fixed_stderr("atm-mcp: writer start failed");
                return 1;
            };
            let transport = GuardedTransport::new(tokio::io::stdin(), writer, std::sync::Arc::clone(&sup));
            match AtmMcp::new(std::sync::Arc::clone(&sup)).serve(transport).await {
                Ok(running) => match running.waiting().await {
                    Ok(_) if sup.is_terminal() => 1,
                    Ok(_) => 0,
                    Err(_) => 1,
                },
                // The peer may close stdin before starting an MCP session. That is a normal shutdown.
                Err(rmcp::service::ServerInitializeError::ConnectionClosed(_)) => 0,
                Err(_) => 1,
            }
        }
    });
    if sup.id_violation() {
        fixed_stderr("atm-mcp: request id reused after cancellation; session ended");
    }
    // Exit directly: a blocked stdin read or native read thread must never delay process exit.
    std::process::exit(code);
}
