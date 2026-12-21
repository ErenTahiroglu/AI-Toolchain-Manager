# Short independent-review prompt: R31-01 only (Round 3.3)

Reference date 2026-12-20. Repository `ErenTahiroglu/AI-Toolchain-Manager`, branch `review/mcp60-s1-windows-v3`. Review the exact source SHA named in `ROUND_3_3_RECONCILIATION.md`. Do not change anything. Do not open a pull request. Report in short, plain sentences.

Question: is finding R31-01 (disposable-fixture identity binding) closed? Judge only this finding and the regressions it touches. Do not review R31-02..R31-05 again.

Check, from source:
1. Creation is native and create-only. `src-tauri/src/e2e_guard.rs` `create_fixture`: an existing root is refused; the pinned identities are those of the created objects (note the stated macOS limit).
2. Every fixture operation consumes a verified handle. Use the call-path table in `ROUND_3_3_RECONCILIATION.md`. Try to find any pathname reopen after the last verified handle: export write, MCP checkpoint read (`atm-mcp/tests/e2e.rs`), status write (`mcp_status::Target::bound`, `publish`), MCP status read (`atm-mcp/tests/e2e_chain.rs`), read-back, final check.
3. Writer and reader identities are the same two numbers on Windows and on macOS (`managed_fs_windows.rs`, `managed_fs_unix.rs`, `atm-mcp/src/snapshot_reader.rs` `folder_id`).
4. The reader entry point `read_file_under_bound` is not reachable by an ordinary MCP client; the default build gains no capability; six default tools and the withheld status tool are unchanged.
5. The tests run the real write and read paths. A replaced application folder (root unchanged), a replaced root, a valid-looking replacement checkpoint and status record, bad pins, redirected ancestors, preserved descendants. A test that the OS refused is reported as `PROTECTED_BY_OS` or `NOT_RUN`, not as a run scenario.
6. No application-directed recursive cleanup exists.
7. Hosted run on both OS: required-test lists, the markers `E2E_FIXTURE_CREATED`, `E2E_FIXTURE_STILL_BOUND`, `E2E_CHAIN_OK`, 0 artifacts, protected refs unchanged.

End with one word: `R31_01_ACCEPTED` or `R31_01_CHANGES_REQUIRED`, and a list of findings with severity.
