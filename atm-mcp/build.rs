//! CR-04: the CI-only test feature `synthetic-e2e` must never be part of an optimized or distribution build.
//!
//! The older guard in `src/lib.rs` tests `debug_assertions`, which a custom profile can switch on in an optimized build. This script
//! decides from the profile facts Cargo gives it instead: any optimization level other than 0, or the release profile, is refused.
//! The CI test builds use the default `dev` and `test` profiles (opt-level 0). Cargo supplies the facts; nothing here reads a path.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=OPT_LEVEL");
    println!("cargo:rerun-if-env-changed=PROFILE");
    if std::env::var_os("CARGO_FEATURE_SYNTHETIC_E2E").is_none() {
        return;
    }
    let opt = std::env::var("OPT_LEVEL").unwrap_or_default();
    let profile = std::env::var("PROFILE").unwrap_or_default();
    if opt != "0" || profile == "release" {
        panic!("synthetic-e2e is a CI test feature; it must never be part of an optimized or release build (OPT_LEVEL={opt}, PROFILE={profile})");
    }
}
