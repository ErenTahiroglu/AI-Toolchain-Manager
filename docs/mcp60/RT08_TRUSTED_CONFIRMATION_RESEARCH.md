# RT-08: trusted local confirmation surface (research only)

Status: RESEARCH, 2026-12-08. No code change, no new dependency, no prompt shown, no credential touched, no real installation or
removal enabled. The local consent stays labelled as an IN-APP CONFIRMATION MODEL (`src-tauri/src/consent.rs` header: "not
authentication and not cryptographic proof that a person was present"). Real authorization stays gated until a trusted confirmation
threat model is approved by the owner and verified (master order 5.3). Builds on `docs/phase-3d1/WINDOWS-HELLO-THREAT-MODEL.md`
(properties P1–P7) and does not repeat it.

## 1. The finding

A compromised main WebView can call `prepare_install` → `confirm_install` with the offer id, the preview digest and
`acknowledged: true`. The backend cannot tell this from a click. The capability file (`src-tauri/capabilities/default.json`, typed
commands only, no shell/fs/http plugin), the IPC origin check and the CSP (`script-src 'self'`, `connect-src ipc:`, no frames, no
remote content) make a compromise hard, but they are not a presence check. The MCP stdio server has no command route into the
desktop (RT-07 adds a read-only status file, not a route).

## 2. Attackers, ordered by strength

| A | Attacker | Example | Can an in-WebView click stop it? |
|---|---|---|---|
| A1 | Accident, drift, unattended automation | a script or agent that only uses the MCP tools | yes (no route; human path only) |
| A2 | Hostile content inside the WebView | a rendering bug with catalog or project text, a malicious dependency in the frontend bundle | NO: it can send the same IPC calls |
| A3 | Another program of the same user | an agent with a shell, malware in the user session | NO: it can drive the UI, inject input, edit the database, or replace the binary |
| A4 | Administrator or kernel | | out of scope |

The smallest credible improvement closes A2 and leaves A3 explicitly open. Nothing local and free closes A3 for an unpackaged
same-user application (P7 in the Hello threat model).

## 3. Candidate surfaces

All candidates are started by the BACKEND after `confirm_install` arrives, so the WebView cannot answer them. Each shows the operation in
the OS's own UI before the transaction starts. Each gives "deny" on any error, timeout or cancel.

| # | Surface | Windows | macOS (M4) | Closes A2 | Closes A3 | Cost / change |
|---|---|---|---|---|---|---|
| S1 | Native modal dialog with fixed text | `TaskDialogIndirect` / `MessageBoxW` (Win32, `windows-sys` feature `Win32_UI_WindowsAndMessaging`) | `NSAlert` (AppKit, via `objc2-app-kit`) | yes: the WebView cannot press it | no: same-user programs can send input (same integrity level) | free; one small dependency feature per OS; no OS setting |
| S2 | OS user-presence verification with caller text | `UserConsentVerifier::RequestVerificationAsync(message)`; for a desktop window the interop `IUserConsentVerifierInterop::RequestVerificationForWindowAsync(hwnd, message)` | `LAContext.evaluatePolicy(.deviceOwnerAuthentication, localizedReason:)` (Touch ID or the login password) | yes | partly: input injection cannot pass a PIN/biometric, but a same-user program can make the request itself or patch the process | free; `Security_Credentials_UI` is already a dependency (availability probe in `os_hello.rs`); needs Hello/Touch ID configured, else fall back to S1 |
| S3 | Hello key signature (Phase 3D-1 design) | `KeyCredential::RequestSignAsync` | none (no equal API used here) | yes | no (P6, P7 open; generic prompt without caller text) | already analysed; not activated; heavier |
| S4 | Second restricted WebView window for confirmation only | Tauri window with its own capability (only the confirm command) and static local content | same | partly: removes data-driven XSS in the main window, not a frontend supply-chain attacker | no | free; still a WebView |
| S5 | Secure desktop (UAC-style) | needs elevation or a service | not available to apps | yes | mostly | REJECTED: elevation and OS changes are outside the rules |

Notes:
- S2 differs from S3 in one important way: the caller supplies the text that the OS shows (Windows `message`, macOS
  `localizedReason`). So the person sees "ATM: install <tool> <version>?" in the OS prompt, which S3 cannot do (P6 is better, not
  proven: the text comes from our process, so an attacker in the process can change it).
- S2 returns only a verdict to our own process. It is not a signature and not evidence for a third party. It must never be shown as
  "verified" in MCP output (RT-07 `humanDecision` stays `NOT_RECORDED`).
- Windows Hello stays OPTIONAL (#21): the policy decides "S1 only" or "S2 when available, else S1". It is never required for the
  synthetic operations.
- Facts marked as API behaviour come from the public API documentation; none was exercised on the owner's PC in this phase (no prompt
  was shown). The `os_hello` probe earlier reported "user-consent verifier available" on the development PC.

## 4. Recommendation (for an owner decision, not implemented)

1. Keep the current label (in-app confirmation model) for all synthetic operations. No change is required for this build.
2. Before any real operation: add S1 as a backend-started native confirmation between the consent grant and the transaction, with a
   fixed, closed text (tool id, version, action, the first 12 hex characters of the plan reference, "Bu onay, aynı kullanıcıyla
   çalışan programlara karşı koruma sağlamaz"), default button = Cancel, timeout = deny. Record the result in the audit row as
   `native_confirmation: confirmed|declined|unavailable`.
3. Offer S2 as the optional stronger policy (Windows Hello / Touch ID), with caller text, falling back to S1, never to the WebView alone.
4. State the residual risk in the UI and docs: a program that runs as the same user can still approve (A3). This model protects against
   hostile WebView content (A2) and accidental automation (A1) only.
5. Tests before activation: (a) unit: the consent grant without a native confirmation result never reaches the transaction; (b) the
   dialog function is injected, so CI tests can feed confirmed / declined / timeout / unavailable without showing a window; (c) a
   source pin that no WebView command can set the native result; (d) a manual owner check on the M4 Mac and on the Windows PC,
   separately authorised.

Why this is the smallest credible step: S1 is free, needs no account, no hardware, no OS change and no elevation; it is one function
per OS; it moves the decision out of the WebView, which is exactly the RT-08 gap. S2 adds presence for people who already use Hello or
Touch ID, with the same code path.

## 5. What this does NOT change

- No real installation or removal; jq authorization unchanged; NEXT-13 not resumed.
- No new command, capability, dependency or plugin in this build.
- The MCP server stays read-only; it cannot request or observe a confirmation.
- RT-08 stays OPEN until the owner chooses a surface and the implementation passes independent review.

## 6. Decision needed from the owner (when real operations are considered)

| Option | Meaning |
|---|---|
| D1 | S1 native dialog required before every real operation (recommended minimum). |
| D2 | D1 plus optional S2 (Hello / Touch ID) as a stronger policy. |
| D3 | Keep the in-app model and accept A2 (not recommended for real operations). |
