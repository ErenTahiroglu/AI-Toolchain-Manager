# atm-mcp zero-cost delivery: research and prototype plan (remediation Phase 7)

Status: RESEARCH + CI PROTOTYPE, 2026-12-09. No Store account, no identity verification, no agreement, no upload, no name reservation,
no public release. Spending: 0 USD. Licence unchanged (PolyForm-Noncommercial). Smart App Control, Defender and Gatekeeper are not
changed or bypassed.

## 1. Sources (read 2026-12-09)

| Source | Page date | Facts used |
|---|---|---|
| [Code signing options](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/code-signing-options) | 2026-11-10 | Store MSIX: "code signing is free and handled for you automatically" (Microsoft re-signs after certification). Azure Artifact Signing "~$9.99/month"; "Individual developers are currently limited to the USA and Canada". OV certificate "$150–300/year". EV "$400+/year". SignPath Foundation: free for qualifying open-source projects. Self-signed: "Dev/testing only". The page does not say that the Store certificate can be used outside the Store. |
| [Open a developer account](https://learn.microsoft.com/en-us/windows/apps/publish/partner-center/open-a-developer-account) | 2026-10-29 | "there are no registration fees for either account type"; entry at storedeveloper.microsoft.com; identity verification with a government-issued ID and a selfie; individual accounts are for distribution "not in relation to their business, trade, or profession". No country list on the page. |
| [Packaging a CLI executable as MSIX (winapp CLI)](https://learn.microsoft.com/en-us/windows/apps/dev-tools/winapp-cli/guides/packaging-cli) | 2026-08-19 | `winapp manifest generate`, a hand-added `uap5:ExecutionAlias`, a dev certificate that must be trusted (admin), `winapp pack`, `Add-AppxPackage`; "run your CLI by name from any terminal window". Nothing about stdin/stdout pipes or launch by another process. |
| [Free registration for individual developers (Windows Developer Blog)](https://blogs.windows.com/windowsdeveloper/2025/09/10/free-developer-registration-for-individual-developers-on-microsoft-store/) | 2025-09-10 | Free individual registration. |
| Community reports ([AdamBraden/AppExecutionAlias](https://github.com/AdamBraden/AppExecutionAlias), [xefm PR 985](https://github.com/crftwr/xefm/pull/985)) | – | `CreateProcess` on an execution alias works and gives package identity. Not an official statement about stdio. |

## 2. Route comparison

| Route | Cost | Who must act | Trusted by SAC / SmartScreen | Status |
|---|---|---|---|---|
| R1 Microsoft Store MSIX, Store-signed | 0 USD | Owner: Store account, ID + selfie, agreement, certification | Yes, after Store install | BLOCKED on owner actions (not authorized in this order). Eligibility of an individual in Türkiye: not stated on the page; UNKNOWN until the owner opens the sign-up page. |
| R2 OV / EV certificate, Authenticode exe | 150–400+ USD/year | Owner purchase + hardware token | Yes (OV builds reputation) | REJECTED: cost. |
| R3 Azure Artifact Signing | ~9.99 USD/month | – | Yes | REJECTED: cost, and individuals limited to USA/Canada. |
| R4 SignPath Foundation | 0 | – | Yes | NOT ELIGIBLE: needs an OSI open-source licence; PolyForm-Noncommercial is not one. |
| R5 Self-signed MSIX (dev certificate) | 0 | Each user trusts the certificate as admin | Only where that certificate is trusted; SAC behaviour UNKNOWN | Prototype only (section 3). Not a distribution route: asking users to trust a private root is not acceptable. |
| R6 macOS arm64 unsigned build from source | 0 | Owner builds on the M4 Mac | Locally built binaries are not quarantined; Gatekeeper is not changed | Procedure in section 4; NOT_RUN. |
| R7 WSL2 / container / Node / Python | 0 | – | – | NOT USED: only as a portability architecture, never to bypass an OS refusal. Native Rust already satisfies the properties; no need found. |

Selected route: R1 (Store-signed MSIX) is the only zero-cost route that gives a trusted Windows binary. It needs owner actions that this
order does not authorize. So Windows delivery stays BLOCKED with an explicit owner step (section 5). R6 is the macOS route.

## 3. MSIX prototype (disposable GitHub-hosted Windows runner only)

Open questions the documents do not answer, and that only a real run can answer:
- Q1 Does an MCP host's pipe reach the packaged process through the execution alias (stdin, stdout, EOF, exit)?
- Q2 Is stdout still only JSON-RPC lines?
- Q3 Where does the packaged server look for the evidence files (package identity, AppData virtualization)? The reader opens the known
  folder from the process token and only reads; MSIX redirects writes, not plain reads, so the expectation is the same folder. Must be
  observed.

The CI step `MSIX prototype` in `.github/workflows/mcp-mvp-review.yml` (Windows job, hosted runner only) does this with Windows SDK tools
already on the image: release build without features → `AppxManifest.xml` with `uap5:ExecutionAlias` `atm-mcp-proto.exe` and
`runFullTrust` → `makeappx pack` → a self-signed certificate made in the runner (never exported out of it) → `signtool sign` →
trust in the runner's machine store → `Add-AppxPackage` → a Python probe starts the ALIAS with pipes, sends initialize, tools/list,
`atm_runtime_status_v2` and `atm_checkpoint_summary_v2`, closes stdin, and checks the exit and every stdout line. It prints
`MSIX_PROTOTYPE ...` markers. The runner is discarded after the job. A failure is reported, not hidden; it does not block the other
evidence because the step is a prototype (`continue-on-error`), and its marker is listed in the closure matrix.

What a PASS would show: the alias carries stdio on a hosted Windows Server runner with a self-signed package. What it would NOT show:
Store certification, SAC behaviour on a client PC, SmartScreen, a real host (Claude Code / Codex) or behaviour on the owner's PC.

## 4. macOS M4 owner procedure (NOT_RUN)

1. On the Mac, install Rust with rustup (stable). Clone the repository; check out the reviewed commit.
2. `cd atm-mcp && cargo build --release --locked --target aarch64-apple-darwin`.
3. `shasum -a 256 target/aarch64-apple-darwin/release/atm-mcp`; compare with the CI value of the same commit (CI prints the hash in the
   release step once Phase 8 adds it). A difference is not proof of tampering (paths are embedded), but record it.
4. Register in a host with the absolute path (see `MCP_PACKAGING_AND_HOST_SETUP.md` section 4). Do not change Gatekeeper; a binary you
   built locally is not quarantined. If macOS refuses it, record the refusal and stop.
5. Check: tools/list has 7 names; `atm_runtime_status_v2` facts; `atm_checkpoint_summary_v2` says `NOT_ASSESSED` before any export.

## 5. Owner decision needed for Windows delivery (not asked now; no new authority used)

To use R1 the owner must, personally: open storedeveloper.microsoft.com, choose "Individual developer", verify identity (ID + selfie),
accept the agreement, reserve a name, upload the MSIX and pass certification. Each of these is outside this order. Until then, Windows
delivery is: build from source on a computer whose policy allows it, or no delivery.
