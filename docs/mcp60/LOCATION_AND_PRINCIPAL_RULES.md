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

## Round 3 (R2-08): the final file's owner AND DACL (Windows)

- Rule: the final evidence file is owned by the token user AND its DACL is exactly the inherited owner-rights ACE: `D:(A;ID;FA;;;OW)` or
  `D:AI(A;ID;FA;;;OW)` (the same ACL, rendered with or without the auto-inherited flag). Any other DACL, including an extra reader or a
  protected explicit ACE, is refused.
- Measured on a Windows 11 account (author machine): a file created with an explicit owner descriptor inside a folder with
  `D:P(A;OICI;FA;;;OW)` reads back as `D:(A;ID;FA;;;OW)`. Hosted CI measures the writer's own files (NtCreateFile) in the same way: the
  writer reads the facts back after publication and reports `CI_EXPORT_PUBLISHED_UNVERIFIED` if they differ.
- Reader: `snapshot_reader.rs` `is_owner_only_file` (owner + DACL on the open handle). Writer: `FileH::verify_owner_only` on the staged file (before publication) and `Dir::read_published_verified` on the final file (R3.1;
  the older name-based `Dir::verify_file_owner_only` remains for tests). The pair of texts is pinned equal by `parity.rs`.
- N10 (R3.1), what the DACL check is and is not: it compares the SDDL text of the descriptor with TWO accepted strings. Those strings are the
  forms that were MEASURED on the author's account (`D:(A;ID;FA;;;OW)`) and the same ACL with the auto-inherited flag. It is not a
  semantic evaluation of effective access: it does not interpret group membership, deny entries, integrity labels or inheritance beyond the
  string, and a differently rendered but equivalent descriptor is refused (fails closed). An environment that renders the owner-rights ACE
  differently makes exports fail with a clear error; it never makes a wrong file accepted. Round 3.1 reads the staged file, the final
  file and an identical existing file through ONE open handle each (`FileH::verify_owner_only`, `Dir::read_published_verified`).
- Limits: same-user authenticity is not claimed (a program of the same user can rewrite the file and its ACL). The SDDL text is a string
  comparison of a measured form, not a full effective-access evaluation. macOS keeps the owner check for the file and the 0700, no-allow-ACL
  check for the folder; no stricter macOS file contract is claimed.
- Existing folders: an existing group-owned (Administrators-owned) evidence folder or file still fails closed. Nothing is migrated,
  recreated or deleted.

