//! ATM read-only stdio MCP prototype. A standalone package: it embeds public catalog data and opens no database, socket or process.
//! Since S2-C2 it reads exactly ONE fixed file (the desktop-exported checkpoint snapshot, `snapshot_reader`); it writes no file.
pub mod catalog;
pub mod guard;
pub mod server;
pub mod snapshot;
pub mod snapshot_reader;
pub mod tools;
