//! ATM read-only stdio MCP prototype. A standalone package: it embeds public catalog data and opens no database, socket or process.
//! It reads exactly TWO fixed files in one owner-only folder, both through `snapshot_reader` (S2-C2: the desktop-exported checkpoint
//! snapshot; RT-07: the desktop's latest proposal status record); it writes no file.
// RT-07 (review M2): the end-to-end test feature never reaches an optimized build.
#[cfg(all(feature = "synthetic-e2e", not(debug_assertions)))]
compile_error!("synthetic-e2e is a CI test feature; it must never be part of a release build");

pub mod catalog;
pub mod guard;
pub mod server;
pub mod snapshot;
pub mod snapshot_reader;
#[cfg(feature = "synthetic-e2e")]
pub mod status;
pub mod supervisor;
#[cfg(feature = "supervised-tests")]
pub mod test_hooks;
pub mod tools;
pub mod writer;
