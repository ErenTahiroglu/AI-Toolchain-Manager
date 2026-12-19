# Evidence location, volume and principal rules (CR-02, CR-08)

Status: author documentation, 2026-12-19. Not independently accepted.

## 1. Location (CR-08)

The desktop writer and the `atm-mcp` reader use the same base: the per-user local application data folder, then the application folder,
then `mcp-evidence`. `ATM_DATA_DIR` is a test-isolation override on the desktop side only. When it is set, the desktop writes there and
reports `locationMode = ISOLATED_NOT_VISIBLE_TO_MCP`. Otherwise it reports `NATIVE`. The reader never reads `ATM_DATA_DIR`. A caller cannot
select a path through MCP arguments.

## 2. Owner rule on Windows

The folder DACL must be exactly `D:P(A;OICI;FA;;;OW)` (full access for the owner only, protected). The reader also requires that the
folder owner is this process's token user, or this process's token default owner (`owner_principal_accepted` in `snapshot_reader.rs`).

Stated exception: the default owner of an elevated token is the Administrators group. The desktop creates the folder as itself, so the
folder it makes has that same default owner. No other group and no other account is accepted.

Why the writer's DACL-only check is sound, and what it does not prove:

- The writer creates the folder with the SDDL above, so the owner is the creating token's default owner. That value is inside the set the
  reader accepts.
- With `OW` as the only entry, a principal that is not the owner has no access. If a foreign principal owned the folder, the writer could not
  read its DACL and would refuse it as denied.
- The writer does NOT read the owner SID and compare it with its token. A same-privilege or administrator actor that can take ownership is
  outside this guarantee. This is a residual risk, stated here and not closed. Closing it needs new Windows token FFI on the writer side.

## 3. Volume rules

- Reader (both OS): every opened level must be a local volume; the file must be on the same volume as the evidence folder; a remote volume
  refuses the read.
- macOS writer rule: a local mount at `mcp-evidence` is refused by the writer (child-volume rule). The reader compares the file to the evidence
  folder, not the evidence folder to its application parent. This difference is a known mismatch. It is the safe direction: the writer refuses
  first, so no file is written there. It is not closed in this round.
- Windows: the drive letter is opened through the DOS namespace and the opened handle is checked as non-remote. No canonical volume root is
  proven. No claim is made for subst or mapped drives.

## 4. What is NOT RUN

Foreign-principal, mapped-drive, remote-volume and real-mount cases were not run. A remote filesystem may be contacted by `openat` before
`fstatfs` refuses it on macOS. The reader never claims otherwise. Read results stay unattested: a same-user process can forge the files.

## 5. Tests

- Unit: `owner_rule_tests` (user, default owner, foreign principal) run with no token and no network.
- Contract: `atm-mcp/tests/parity.rs` pins the shared writer/reader constants and location functions by source text.
- Environment observation (not a test): a foreign local group (`CodexSandboxUsers`) has write rights on profile ancestor folders on the
  author's machine. ATM checks were not weakened for it.
