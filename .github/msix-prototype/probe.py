"""Remediation Phase 7 MSIX prototype probe (CI only).

Usage: probe.py <package-folder-for-logos>   -> writes the three PNG logos and exits
       probe.py --probe                      -> starts the execution alias with pipes and checks the MCP exchange

Prints closed MSIX_PROTOTYPE markers only (booleans, counts, closed codes). Never prints a path or a user name.
"""
import json
import os
import shutil
import struct
import subprocess
import sys
import zlib

ALIAS = "atm-mcp-proto.exe"
# The commit/run/attempt of the synthetic desktop export that the earlier E2E step created on this runner (mcp_export_tests.rs).
E2E_BINDING = {"commitSha": "dd37b04f730569c3a8ad1b929ee6b80052ef22e2", "runId": 41217731446, "runAttempt": 1}


def png(size):
    raw = b"".join(b"\x00" + b"\x00\x00\x00\x00" * size for _ in range(size))
    chunk = lambda kind, data: struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data) & 0xFFFFFFFF)
    head = struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", head) + chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b"")


def write_logos(folder):
    for name, size in (("StoreLogo.png", 50), ("Square150.png", 150), ("Square44.png", 44)):
        with open(os.path.join(folder, name), "wb") as f:
            f.write(png(size))


def line(obj):
    return (json.dumps(obj, separators=(",", ":")) + "\n").encode("utf-8")


def probe():
    alias = shutil.which(ALIAS)
    print(f"MSIX_PROTOTYPE alias_found={alias is not None}")
    if alias is None:
        return 1
    call = lambda i, name, args: {"jsonrpc": "2.0", "id": i, "method": "tools/call", "params": {"name": name, "arguments": args}}
    messages = [
        {"jsonrpc": "2.0", "id": 1, "method": "initialize",
         "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "msix-probe", "version": "0"}}},
        {"jsonrpc": "2.0", "method": "notifications/initialized"},
        {"jsonrpc": "2.0", "id": 2, "method": "tools/list"},
        call(3, "atm_runtime_status_v2", {}),
        call(4, "atm_checkpoint_summary_v2", E2E_BINDING),
    ]
    proc = subprocess.Popen([alias], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    try:
        out, err = proc.communicate(b"".join(line(m) for m in messages), timeout=60)
        timed_out = False
    except subprocess.TimeoutExpired:
        proc.kill()
        out, err = proc.communicate()
        timed_out = True
    lines = [l for l in out.split(b"\n") if l.strip()]
    parsed = []
    all_json = True
    for l in lines:
        try:
            parsed.append(json.loads(l))
        except ValueError:
            all_json = False
    by_id = {m.get("id"): m for m in parsed if isinstance(m, dict)}
    tools = by_id.get(2, {}).get("result", {}).get("tools", [])
    status = by_id.get(3, {}).get("result", {}).get("structuredContent", {})
    v2 = by_id.get(4, {}).get("result", {}).get("structuredContent", {})
    caps = status.get("capabilities", {}) if isinstance(status, dict) else {}
    print(f"MSIX_PROTOTYPE timed_out={timed_out} exit_code={proc.returncode} stdout_lines={len(lines)} all_json={all_json} "
          f"stderr_bytes={len(err)}")
    print(f"MSIX_PROTOTYPE protocol={by_id.get(1, {}).get('result', {}).get('protocolVersion')} tools={len(tools)} "
          f"fileRead={caps.get('fileRead')} network={caps.get('network')}")
    print(f"MSIX_PROTOTYPE checkpoint_v2 snapshotStatus={v2.get('snapshotStatus')} reason={v2.get('reason')}")
    ok = (not timed_out and proc.returncode == 0 and all_json and len(lines) == 4 and len(tools) == 7
          and caps.get("network") == "NONE_BY_DESIGN" and v2.get("snapshotStatus") in ("DESKTOP_REPORTED", "NOT_ASSESSED"))
    print(f"MSIX_PROTOTYPE result={'PASS' if ok else 'FAIL'}")
    return 0 if ok else 1


if __name__ == "__main__":
    if len(sys.argv) == 2 and sys.argv[1] == "--probe":
        sys.exit(probe())
    if len(sys.argv) == 2:
        write_logos(sys.argv[1])
        sys.exit(0)
    sys.exit(2)
