# Run log (author record)

Verified candidate: commit 4150a401aad8e31a88fc8be09b4789e3584735b4 on review/mcp60-s1-windows-v3, hosted run 50526362290: both jobs green. A later commit may add only this file (documentation); the verified code is 4150a40.

```
== windows
DESKTOP_SUITE_TOTAL binaries=3 passed=1137 failed=0 ignored=4 filtered=0
E2E_CHAIN_OK target=x86_64-pc-windows-msvc root=disposable removed=true
MCP_RELEASE commit=4150a401aad8e31a88fc8be09b4789e3584735b4 target=x86_64-pc-windows-msvc rustc=1.100.1 profile=release features=none locked=true sha256=5949eae8db5740968f5c943b0531a48afe12a171302864232430483b8d86f639 byt
MCP_VERIFY_OK feature_sets=4 target=x86_64-pc-windows-msvc
MSIX_PROTOTYPE cleanup_complete=True
MSIX_PROTOTYPE result=PASS
== macos
DESKTOP_SUITE_TOTAL binaries=3 passed=1145 failed=0 ignored=4 filtered=0
E2E_CHAIN_OK target=aarch64-apple-darwin root=disposable removed=true
MCP_RELEASE commit=4150a401aad8e31a88fc8be09b4789e3584735b4 target=aarch64-apple-darwin rustc=1.100.1 profile=release features=none locked=true sha256=4fa84fd23fe8bdc07343bb3fb0192d4e0aac250a7a2879d8f6f4e9b6b325c8aa bytes
MCP_VERIFY_OK feature_sets=4 target=aarch64-apple-darwin
```

Earlier runs: 50503489918 (b17373e green), 50511879114 (macOS dead-code, fixed), 50514685269 (macOS needless_bool, fixed), 50516794793 (macOS bash 3.2; Windows cancelled by a newer push), 50519588268 (MSIX cleanup gate found a real problem, fixed), 50523448891 (ca59739 green both OS, MSIX cleanup_complete=True).
Not run: permanent ci.yml on a hosted runner; any real operation; independent review.
