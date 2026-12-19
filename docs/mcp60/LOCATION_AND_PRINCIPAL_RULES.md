# Evidence location, volume and principal rules (CR-02, CR-08)

Status: author documentation, 2026-12-19. Not independently accepted. The `src-tauri` parts compile and run only on hosted CI (EL-02).

## 1. Location (CR-08)

The desktop writer and the `atm-mcp` reader use the same base: the per-user local application data folder, then the application folder,
then `mcp-evidence`. `ATM_DATA_DIR` is a test-isolation override on the desktop side only. When it is set, the desktop writes there and
reports `locationMode = ISOLATED_NOT_VISIBLE_TO_MCP`. Otherwise it reports `NATIVE`. The reader never reads `ATM_DATA_DIR`. A caller cannot
select a path through MCP arguments.

## 2. Principal rule on Windows (one rule, both sides)

Rule: the owner of the evidence folder AND of the evidence file is this process's token USER. The folder DACL is exactly
`D:P(A;OICI;FA;;;OW)` (full access for the owner only, protected).

- There is NO group exception. An earlier draft accepted the token's default owner as a stated exception. It was removed because it is not
  necessary: a creator may always set the owner of a new object to its own user SID, and an owner that is a group (Administrators in an
  elevated token) would extend "owner only" to every member of that group.
- Writer (`managed_fs_windows.rs`): `create_child_dir` and `create_file`, the only two creation sites, pass a creation descriptor with the
  token user as explicit owner (`owner_descriptor`). `verify_owner_only` reads OWNER and DACL (`GetSecurityInfo` info 5) and requires the DACL
  text AND the owner rule.
- Reader (`snapshot_reader.rs`): the folder check (`is_owner_only`) and the new file check (`is_owned_by_principal`, file opened with
  `READ_CONTROL`) apply the same rule. A foreign file owner is refused as `SNAPSHOT_PATH_REFUSED` (the closed error vocabulary is unchanged).
- One rule text: `owner_principal_accepted` is the same function text in both crates. `tests/parity.rs` pins that, pins the explicit owner at
  creation, and pins that neither side mentions the token's default owner.
- Effect on existing data: a folder created by an older build in an ELEVATED context is owned by the Administrators group and is now refused
  (fail closed, evidence unavailable) until it is recreated. A non-elevated folder is owned by the user and stays valid. The data is synthetic
  and re-creatable. This is stated, not hidden.
- Test fixtures (`atm-mcp/tests/reader.rs`) create folders and files with the user SID as explicit owner, as the writer does. This is a fixture
  detail, not a weakening: the product code has no special case for test environments or for any sandbox group.

## 3. Principal rule on macOS

The reader requires the evidence folder owned by the effective user, no group or other permission bit, and no ALLOW entry in an extended
ACL. New in this round: the evidence file must be owned by the effective user. macOS compiles only on hosted CI.

## 4. Volume rules (both operating systems)

- Every opened level must be a local volume, and the evidence file must be on the same volume as the evidence folder (unchanged).
- New: the evidence folder must be on the same volume as its application parent, as the desktop writer already requires. A local mount at
  `mcp-evidence` is therefore refused by the reader too (`SNAPSHOT_PATH_REFUSED`). The earlier mismatch (reader accepted, writer refused) is closed.
- Windows: the drive letter is still opened through the DOS namespace and the opened handle is checked as non-remote. No canonical volume
  root is proven. No claim is made for `subst` or mapped drives.

## 5. What is NOT RUN (stated, not closed)

- A foreign owner, a foreign principal with access, a mapped or remote volume, and a real mount at `mcp-evidence` were not run on any machine.
  The decision logic is covered by unit tests; the native calls are covered only on the happy path (hosted CI). Creating a foreign-owner
  object needs privileges that neither the author's machine nor a hosted job should be asked for.
- A remote filesystem may be contacted by `openat` before `fstatfs` refuses it on macOS.
- Read results stay unattested: a process of the same user can forge the files.

## 6. Environment observation (not a test, no code change)

A foreign local group (`CodexSandboxUsers`) has write rights on profile ancestor folders on the author's machine. ATM checks were not
weakened for it and contain no case for it.
