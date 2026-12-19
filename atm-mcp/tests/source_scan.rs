//! Supportive static checks only. A source scan is NOT an operating-system guarantee: it cannot show that no socket, file or process is
//! ever created by a dependency, and a feature compiled into tokio is not proof it was invoked. These tests only catch an accidental
//! use of an obviously forbidden API in THIS package's own source.

use std::path::PathBuf;

fn sources() -> Vec<(String, String)> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut out = Vec::new();
    for e in std::fs::read_dir(&dir).expect("src dir").flatten() {
        let p = e.path();
        if p.extension().and_then(|x| x.to_str()) == Some("rs") {
            out.push((p.file_name().unwrap().to_string_lossy().into_owned(), std::fs::read_to_string(&p).expect("read source")));
        }
    }
    out.sort();
    out
}

/// Code lines only: whole-line comments are dropped (they describe, they do not call).
fn code(src: &str) -> String {
    src.lines().filter(|l| !l.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n")
}

#[test]
fn t22c_no_forbidden_apis_in_the_package_source() {
    let forbidden = [
        "std::fs",
        "std::net",
        "std::env::",
        "std::os::",
        "tokio::fs",
        "tokio::net",
        "tokio::process",
        "tokio::signal",
        "TcpListener",
        "TcpStream",
        "UdpSocket",
        "UnixListener",
        "Command::new",
        "File::",
        "OpenOptions",
        "read_dir",
        "create_dir",
        "remove_file",
        "winreg",
        "RegOpenKey",
        "reqwest",
        "hyper",
        "http::",
        "println!",
        "eprintln!",
        "print!(",
        "dbg!",
        "unsafe",
        "std::process::Command",
        "spawn_blocking",
        "rusqlite",
        "tauri",
    ];
    // S2-C2: the ONE reader file may use the read-side file API, OS extensions and FFI; every other token stays forbidden there too
    // (RT-02: also the environment), and `reader_file_is_read_only_and_every_unsafe_has_a_safety_comment` pins what it may do.
    let reader_exempt = ["std::fs", "std::os::", "File::", "OpenOptions", "unsafe"];
    // CR-01: the blocking pool is used in exactly one file, `server.rs`, for the native reads (`tools::Plan::Native`).
    let blocking_exempt = ["spawn_blocking"];
    for (name, src) in sources() {
        let c = code(&src).replace("std::process::exit", "EXIT_ONLY");
        for f in forbidden {
            if name == "snapshot_reader.rs" && reader_exempt.contains(&f) {
                continue;
            }
            if name == "server.rs" && blocking_exempt.contains(&f) {
                continue;
            }
            // CR-01: the feature-gated test hooks read the environment; no other file may.
            if name == "test_hooks.rs" && f == "std::env::" {
                continue;
            }
            assert!(!c.contains(f), "{name} contains forbidden API {f:?}");
        }
        assert!(!c.contains("std::process"), "{name} uses std::process beyond exit");
    }
}

/// S2-C2: only `snapshot_reader.rs` may touch the file system, and only to read one fixed file.
#[test]
fn reader_file_is_read_only_and_every_unsafe_has_a_safety_comment() {
    let files = sources();
    for (name, src) in &files {
        if name != "snapshot_reader.rs" {
            let c = code(src);
            for token in ["std::fs", "std::env::", "std::os::", "OpenOptions", "unsafe", "extern \"", "#[link"] {
                // CR-01: the feature-gated test hooks (pinned by `test_hooks_are_feature_gated_and_confined_to_their_own_file`) read env.
                if name == "test_hooks.rs" && token == "std::env::" {
                    continue;
                }
                assert!(!c.contains(token), "{name} contains {token:?}; only snapshot_reader.rs may");
            }
        }
    }
    let reader = &files.iter().find(|(n, _)| n == "snapshot_reader.rs").expect("reader exists").1;
    // `NtCreateFile` is the reader's open call; it is pinned below to the one disposition FILE_OPEN (open existing, never create).
    let c = code(reader).replace("NtCreateFile", "NT_OPEN_EXISTING_ONLY");
    for token in [
        ".write(",
        "write_all",
        ".create(",
        "create_new",
        "rename",
        "remove_",
        "set_permissions",
        "set_len",
        "truncate",
        ".append(",
        "read_dir",
        "hard_link",
        "::symlink(",
        "symlink_dir(",
        "symlink_file(",
        "fs::copy",
        "fs::write",
        "set_var",
        "Command",
        "spawn",
        "std::net",
        "CreateFile",
        "DeleteFile",
        "MoveFile",
        "SetFile",
        "RegOpen",
        "fork",
        "exec",
        "O_CREAT",
        "O_WRONLY",
        "O_RDWR",
        "O_TRUNC",
        "FILE_CREATE",
        "FILE_OPEN_IF",
        "FILE_OVERWRITE",
        "FILE_SUPERSEDE",
        "FILE_WRITE",
        "GENERIC_WRITE",
        "DELETE:",
    ] {
        assert!(!c.contains(token), "snapshot_reader.rs contains {token:?}");
    }
    // RT-02: no environment read at all; the location comes from the token / user database
    assert_eq!(c.matches("std::env").count(), 0, "no environment access");
    assert!(!c.contains("var_os") && !c.contains("HOME\""), "no environment variable");
    // the only NT disposition: open an existing object; the one NtCreateFile call passes it
    assert_eq!(c.matches("const FILE_OPEN: u32 = 1;").count(), 1);
    assert_eq!(c.matches("NT_OPEN_EXISTING_ONLY(").count(), 2, "one declaration and one call");
    assert!(c.contains("SHARE_ALL, FILE_OPEN, options"));
    // every open below the root is relative to the checked parent handle, and no path-based open remains
    assert!(c.contains("nt_open(parent.as_raw_handle()") && c.contains("nt_open(dir.as_raw_handle()"));
    assert!(c.contains("openat(parent"));
    assert!(!c.contains("OpenOptions") && !c.contains("symlink_metadata") && !c.contains("GetFinalPathNameByHandleW"));
    // every unsafe block has a SAFETY comment on one of the two lines above it
    let lines: Vec<&str> = reader.lines().collect();
    let mut blocks = 0;
    for (i, line) in lines.iter().enumerate() {
        if line.trim_start().starts_with("//") || !line.contains("unsafe") {
            continue;
        }
        blocks += 1;
        let above = &lines[i.saturating_sub(2)..i];
        assert!(above.iter().any(|l| l.contains("SAFETY:")), "unsafe without SAFETY comment at line {}", i + 1);
    }
    assert!(blocks >= 10, "the FFI calls are all inside unsafe blocks ({blocks})");
    // the FFI surface is exactly the reviewed list
    for decl in [
        // Windows
        "fn SHGetKnownFolderPath(",
        "fn CoTaskMemFree(",
        "fn GetUserProfileDirectoryW(",
        "fn GetFileInformationByHandle(",
        "fn GetFileInformationByHandleEx(",
        "fn GetDriveTypeW(",
        "fn GetCurrentProcess(",
        "fn LocalFree(",
        "fn OpenProcessToken(",
        "fn GetTokenInformation(",
        "fn EqualSid(",
        "fn GetSecurityInfo(",
        "fn ConvertSecurityDescriptorToStringSecurityDescriptorW(",
        "fn NT_OPEN_EXISTING_ONLY(",
        "fn NtQueryVolumeInformationFile(",
        // macOS
        "fn geteuid(",
        "fn getpwuid_r(",
        "fn openat(",
        "fn fstatfs(",
        "fn acl_get_fd_np(",
        "fn acl_get_entry(",
        "fn acl_get_tag_type(",
        "fn acl_free(",
        "fn __error(",
    ] {
        assert_eq!(c.matches(decl).count(), 1, "FFI declaration {decl}");
    }
    let declared = c
        .matches(
            "
        fn ",
        )
        .count()
        - c.matches(
            "
        fn drop(",
        )
        .count();
    assert_eq!(declared, 24, "no other foreign function is declared");
}

#[test]
fn t20b_stdout_discipline_is_enforced_by_lint_and_main_writes_only_to_stderr() {
    let main = std::fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/main.rs")).unwrap();
    assert!(main.contains("#![deny(clippy::print_stdout, clippy::print_stderr, clippy::dbg_macro)]"));
    assert!(main.contains("std::io::stderr()"));
    // CR-01: one writer thread owns stdout. `std::io::stdout()` may appear in main only as the sink handed to `Writer::spawn`.
    let code_main = code(&main);
    assert_eq!(code_main.matches("stdout()").count(), 1, "main may name stdout exactly once");
    assert!(code_main.contains("Writer::spawn(std::io::stdout(), WRITER_BUDGET)"), "main may use stdout only as the writer sink");
    // the panic hook prints a fixed text and never the payload
    assert!(main.contains("set_hook(Box::new(|_|"), "panic hook must ignore the payload");
    assert!(!main.contains("PanicInfo") && !main.contains("PanicHookInfo"));
    let toml = std::fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml")).unwrap();
    assert!(toml.contains("panic = \"abort\""));
}

#[test]
fn guard_checks_the_frame_cap_before_every_append_and_never_replaces_rmcp_dispatch() {
    let guard = std::fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/guard.rs")).unwrap();
    let cap_check = guard.find("> MAX_FRAME_BYTES").expect("cap check");
    let append = guard.find("self.line.extend_from_slice").expect("append");
    assert!(cap_check < append, "the cap must be checked before the append");
    assert!(guard.contains("check_frame(&frame)") && guard.contains("serde_json::from_slice::<RxJsonRpcMessage<RoleServer>>"));
    let server = std::fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/server.rs")).unwrap();
    for needle in ["fn initialize", "fn discover", "fn ping"] {
        assert!(!code(&server).contains(needle), "server.rs must not override {needle}: handshake and discovery stay in rmcp");
    }
    assert!(server.contains("fn supported_protocol_versions"));
}

/// Static: the build-target constant must require the MSVC ABI, not merely Windows on x86_64.
#[test]
fn build_target_cfg_requires_target_env_msvc() {
    let tools = std::fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/tools.rs")).unwrap();
    assert!(tools.contains("cfg!(all(target_os = \"windows\", target_arch = \"x86_64\", target_env = \"msvc\"))"));
    assert!(!tools.contains("cfg!(all(target_os = \"windows\", target_arch = \"x86_64\"))"));
    assert_eq!(tools.matches("x86_64-pc-windows-msvc").count(), 1, "the target name appears only in the cfg-guarded constant");
}

/// Static: the pinned SDK's deprecated `ServerInfo` alias must not be used (strict clippy denies deprecation warnings).
#[test]
fn deprecated_rmcp_server_info_alias_is_not_used() {
    for (name, src) in sources() {
        assert!(!code(&src).contains("ServerInfo"), "{name} uses the deprecated alias ServerInfo; use ServerConfig");
    }
}

#[test]
fn dependency_manifest_is_pinned_narrow_and_standalone() {
    let toml = std::fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml")).unwrap();
    assert!(toml.contains("rmcp = { version = \"=3.9.0\", default-features = false, features = [\"server\", \"transport-io\"] }"));
    assert!(toml.contains("\n[workspace]\n"), "standalone package, not a workspace member");
    for banned in ["git =", "path =", "registry =", "reqwest", "streamable", "auth", "transport-child-process"] {
        assert!(!toml.contains(banned), "manifest mentions {banned}");
    }
    let lock = std::fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.lock")).unwrap();
    assert!(
        !lock.contains("source = \"git+")
            && lock.matches("source = \"registry+https://github.com/rust-lang/crates.io-index\"").count() == 87
    );
    for banned in [
        "name = \"reqwest\"",
        "name = \"hyper\"",
        "name = \"oauth2\"",
        "name = \"rustls\"",
        "name = \"native-tls\"",
        "name = \"jsonwebtoken\"",
        "name = \"axum\"",
    ] {
        assert!(!lock.contains(banned), "lock contains {banned}");
    }
}

/// T25 is a repository-level check (the diff touches nothing outside `atm-mcp/`, and `src-tauri` still has exactly one lib, one bin and one
/// build script). It needs a Git worktree, which a source bundle does not have, so it is not a cargo test: the author report records it.
#[test]
#[ignore = "T25 is verified with `git status` / `cargo metadata` in the real worktree, not inside a bundle"]
fn t25_repository_boundary_is_checked_outside_cargo() {}

/// RT-07 (review M2): the end-to-end feature is off by default, refused in release builds, and changes one function only.
#[test]
fn rt07_the_synthetic_e2e_feature_is_pinned() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let toml = std::fs::read_to_string(root.join("Cargo.toml")).unwrap();
    let features = toml.split("[features]\n").nth(1).expect("features section").split("\n[").next().unwrap();
    let keys: Vec<&str> = features.lines().filter(|l| !l.trim_start().starts_with('#') && !l.trim().is_empty()).collect();
    assert_eq!(keys, ["default = []", "synthetic-e2e = []", "supervised-tests = []"]);
    let lib = std::fs::read_to_string(root.join("src/lib.rs")).unwrap();
    assert!(lib.contains(
        "#[cfg(all(feature = \"synthetic-e2e\", not(debug_assertions)))]\ncompile_error!(\"synthetic-e2e is a CI test feature; it must never be part of a release build\");"
    ));
    let mut sites = 0;
    for (name, src) in sources() {
        // CR-01: the `supervised-tests` switches are pinned by `test_hooks_are_feature_gated_and_confined_to_their_own_file`.
        let n = code(&src).replace("feature = \"supervised-tests\"", "").matches("feature = \"").count();
        match name.as_str() {
            "lib.rs" => assert_eq!(n, 2, "lib.rs: the release guard and the withheld `status` module"),
            "snapshot_reader.rs" => {
                assert_eq!(n, 4, "snapshot_reader.rs: the withheld status file, its selector, its name arm and its reader")
            }
            "tools.rs" => {
                // CR-05: the status surface is withheld from the default build: its constants, schema, function, list entry and two arms,
                // plus the one synthetic function and its empty twin.
                // R2-06: plus the two `FILE_READ` constants (one-file default, two-file test build).
                assert_eq!(n, 16, "tools.rs: withheld status surface, the synthetic function pair and the two file-read values");
                assert!(src.contains("#[cfg(feature = \"synthetic-e2e\")]\nfn synthetic_e2e_entry(id: &str)"));
                assert!(src.contains("#[cfg(not(feature = \"synthetic-e2e\"))]\nfn synthetic_e2e_entry(_id: &str)"));
            }
            _ => assert_eq!(n, 0, "{name} has a feature switch"),
        }
        sites += n;
    }
    assert_eq!(sites, 22); // R2-06: +2 (the two file-read values in tools.rs)
                           // CR-05: every switch is a plain attribute line (no runtime `cfg!` or `if` can stand in for exclusion by construction).
    for (name, src) in sources() {
        for line in code(&src).lines().filter(|l| l.contains("feature = \"synthetic-e2e\"")) {
            let t = line.trim_start();
            assert!(t.starts_with("#[cfg("), "{name}: a synthetic-e2e switch that is not an attribute: {line}");
        }
    }
}

/// CR-01 / CR-04: the delay hooks exist only behind the non-default feature `supervised-tests`, and no production file names them.
#[test]
fn test_hooks_are_feature_gated_and_confined_to_their_own_file() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let lib = std::fs::read_to_string(root.join("src/lib.rs")).unwrap();
    assert!(lib.contains("#[cfg(feature = \"supervised-tests\")]\npub mod test_hooks;"), "test_hooks must be declared behind its feature");
    let toml = std::fs::read_to_string(root.join("Cargo.toml")).unwrap();
    assert!(toml.contains("supervised-tests = []"));
    let default_line = toml.lines().find(|l| l.starts_with("default")).expect("default features line");
    assert_eq!(default_line.replace(' ', ""), "default=[]", "no test feature may be default");
    assert!(toml.contains("name = \"session_delay\"\nrequired-features = [\"supervised-tests\"]"));
    for (name, src) in sources() {
        let c = code(&src);
        if name != "test_hooks.rs" {
            assert!(!c.contains("ATM_TEST_"), "{name} names a test hook variable");
            // every use of the hooks is behind the feature attribute on the line before it
            for (i, line) in c.lines().enumerate() {
                if line.contains("test_hooks::") && !line.trim_start().starts_with("pub mod") {
                    let before = c.lines().nth(i.saturating_sub(1)).unwrap_or("");
                    let before2 = c.lines().nth(i.saturating_sub(2)).unwrap_or("");
                    assert!(
                        before.contains("supervised-tests") || before2.contains("supervised-tests") || line.contains("supervised-tests"),
                        "{name}: test hook use without the feature gate: {line}"
                    );
                }
            }
        }
    }
}

/// CR-04: the guard that keeps the synthetic test feature out of optimized builds decides from the profile facts Cargo gives the build
/// script, not from `debug_assertions` (a custom optimized profile can switch those on).
#[test]
fn cr04_the_optimized_build_guard_does_not_depend_on_debug_assertions() {
    let build = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/build.rs")).expect("build.rs");
    let code: String = build.lines().filter(|l| !l.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n");
    assert!(code.contains("CARGO_FEATURE_SYNTHETIC_E2E") && code.contains("OPT_LEVEL") && code.contains("PROFILE"));
    assert!(!code.contains("debug_assertions"));
}

/// T8: the MCP server has no way to read or change the confirmation policy. The policy lives in the desktop crate only.
#[test]
fn t8_the_mcp_server_contains_no_confirmation_policy_surface() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for entry in std::fs::read_dir(&root).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|e| e == "rs") {
            let text = std::fs::read_to_string(&path).unwrap();
            for needle in
                ["mod confirmation_policy", "confirmation_policy::", "D0NoAdditional", "fn set_mode", "fn revoke_policy", "fn onboard"]
            {
                assert!(!text.contains(needle), "{} must not mention {needle}", path.file_name().unwrap().to_string_lossy());
            }
        }
    }
}
