//! R3.3 (R31-01): the reader side of the disposable-fixture pin. Test code only (the shipped server has no pin, no environment variable and no
//! argument that can name one).
//!
//! The pin is written by the desktop test setup (`src-tauri/src/e2e_guard.rs`, step 0) OUTSIDE the fixture root, create-only, and records the
//! NATIVE identity of the root folder and of the application folder that the setup itself created:
//!
//! ```text
//! atm-e2e-fixture-pin-v2
//! root=<volume 16 hex>:<object 16 hex>
//! app=<volume 16 hex>:<object 16 hex>
//! ```
//!
//! The format is strict: exactly three lines, lowercase hex, one final line feed. Anything else is refused with a fixed reason. A parity test
//! (`tests/test_e2e_fixture_binding_contract.py`) compares this header and layout with the writer's.
#![allow(dead_code)]

use atm_mcp::snapshot_reader::{BoundFixture, FolderId};

pub const PIN_HEADER: &str = "atm-e2e-fixture-pin-v2";

fn id(text: &str) -> Result<FolderId, &'static str> {
    let (v, o) = text.split_once(':').ok_or("E2E_PIN_INVALID")?;
    let hex = |s: &str| {
        if s.len() == 16 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
            u64::from_str_radix(s, 16).map_err(|_| "E2E_PIN_INVALID")
        } else {
            Err("E2E_PIN_INVALID")
        }
    };
    Ok(FolderId { volume: hex(v)?, object: hex(o)? })
}

/// Parses the pin text. Fixed reasons only.
pub fn parse(text: &str) -> Result<BoundFixture, &'static str> {
    let body = text.strip_suffix('\n').ok_or("E2E_PIN_INVALID")?;
    let lines: Vec<&str> = body.split('\n').collect();
    if lines.len() != 3 || lines[0] != PIN_HEADER {
        return Err("E2E_PIN_INVALID");
    }
    let root = lines[1].strip_prefix("root=").ok_or("E2E_PIN_INVALID")?;
    let app = lines[2].strip_prefix("app=").ok_or("E2E_PIN_INVALID")?;
    Ok(BoundFixture { root: id(root)?, app: id(app)? })
}

/// Reads the pin file named by `ATM_E2E_ROOT_PIN` (set by `tools/ci_verify.sh`). A missing variable or file is a refusal, never a fallback.
pub fn load_from_env() -> Result<BoundFixture, &'static str> {
    let path = std::env::var_os("ATM_E2E_ROOT_PIN").ok_or("E2E_PIN_MISSING")?;
    let text = std::fs::read_to_string(path).map_err(|_| "E2E_PIN_MISSING")?;
    parse(&text)
}

/// The disposable root of the hosted run (`ATM_E2E_DISPOSABLE_ROOT`); a missing variable is a refusal.
pub fn root_from_env() -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var_os("ATM_E2E_DISPOSABLE_ROOT").expect("ATM_E2E_DISPOSABLE_ROOT"))
}
