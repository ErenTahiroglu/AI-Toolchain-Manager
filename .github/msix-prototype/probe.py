"""Remediation Phase 7 MSIX prototype probe (CI only).

Usage: probe.py <package-folder-for-logos>   -> writes the three PNG logos and exits
       probe.py --probe                      -> starts the execution alias with pipes and checks the MCP exchange
       probe.py --selftest                   -> checks the pass predicate on fixed facts (no process)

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
# A synthetic binding. Since CR-04 no step writes a snapshot into a real profile, so the packaged server is expected to find NONE.
BINDING = {"commitSha": "dd37b04f730569c3a8ad1b929ee6b80052ef22e2", "runId": 41217731446, "runAttempt": 1}

# CR-07: the closed facts that a PASS requires (exact values, not counts or "one of").
EXPECTED_PROTOCOL = "2025-06-18"
EXPECTED_TOOLS = sorted([
    "atm_catalog_search_v1", "atm_catalog_get_v1", "atm_runtime_status_v2", "atm_checkpoint_summary_v1",
    "atm_checkpoint_summary_v2", "atm_install_proposal_v1",
])  # the DEFAULT build (no synthetic-e2e): atm_proposal_status_v1 is withheld (CR-05)
EXPECTED_FILE_READ = "ONE_FIXED_EVIDENCE_FILE_READ_ONLY"  # R2-06: the DEFAULT build reads one fixed file (the checkpoint snapshot); two only with synthetic-e2e
EXPECTED_SNAPSHOT = ("NOT_ASSESSED", "NO_SNAPSHOT")  # the intended result: the packaged server reads its location and finds no export
# R2-10: how long to wait for the process to be gone after `kill`. A wait without a limit could hold the job (and the cleanup) forever.
KILL_WAIT_SECONDS = 10
PROBE_WAIT_SECONDS = 60
# What a PASS of the NO_SNAPSHOT line means (R2-10): NEGATIVE_BEHAVIOUR. The packaged server started through its alias, answered over the
# pipes, and found NO export file. That does not prove a positive read: no export file is placed in the package context, so reading one is NOT
# shown by this probe. It does not prove a real host, a real user profile, Store identity or distribution either.
SNAPSHOT_EVIDENCE_CLASS = "NEGATIVE_BEHAVIOUR"


def lifecycle_state(timed_out, killed, exit_confirmed):
    """One closed state for the process lifecycle: the three cases are not the same thing and are never merged."""
    if not timed_out:
        return "EXITED_NORMALLY"
    if killed and exit_confirmed:
        return "TIMEOUT_KILLED_EXIT_CONFIRMED"
    return "TIMEOUT_KILLED_EXIT_NOT_CONFIRMED"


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


def run_bounded(argv, payload, wait=None, kill_wait=None):
    """Runs one process with a bounded wait AND a bounded wait after the kill (R2-10). Returns
    (stdout, stderr, returncode, initial_timeout, kill_attempted, exit_confirmed). Nothing here can block without a limit."""
    wait = PROBE_WAIT_SECONDS if wait is None else wait
    kill_wait = KILL_WAIT_SECONDS if kill_wait is None else kill_wait
    proc = subprocess.Popen(argv, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    killed = False
    exit_confirmed = True
    try:
        out, err = proc.communicate(payload, timeout=wait)
        timed_out = False
    except subprocess.TimeoutExpired:
        timed_out = True
        try:
            proc.kill()
            killed = True
        except OSError:
            killed = False  # the kill call itself failed (the process may already be gone): reported as not attempted-successfully
        try:
            out, err = proc.communicate(timeout=kill_wait)  # bounded: an unbounded wait here could hold the job (and its cleanup) forever
        except subprocess.TimeoutExpired:
            out, err = b"", b""
        exit_confirmed = proc.poll() is not None  # the process itself is checked, not only the pipes
    return out, err, proc.returncode, timed_out, killed, exit_confirmed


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
        call(4, "atm_checkpoint_summary_v2", BINDING),
    ]
    out, err, returncode, timed_out, killed, exit_confirmed = run_bounded([alias], b"".join(line(m) for m in messages))
    state = lifecycle_state(timed_out, killed, exit_confirmed)
    print(f"MSIX_PROTOTYPE lifecycle={state} initial_timeout={timed_out} kill_attempted={killed} exit_confirmed={exit_confirmed}")
    lines = [l for l in out.split(b"\n") if l.strip()]
    parsed = []
    all_json = True
    for l in lines:
        try:
            parsed.append(json.loads(l))
        except ValueError:
            all_json = False
    facts = facts_from(parsed, lines=len(lines), all_json=all_json, timed_out=timed_out, exit_code=returncode, stderr_bytes=len(err))
    facts["lifecycle"] = state
    print(f"MSIX_PROTOTYPE timed_out={timed_out} exit_code={returncode} stdout_lines={len(lines)} all_json={all_json} "
          f"stderr_bytes={len(err)}")
    print(f"MSIX_PROTOTYPE protocol={facts['protocol']} tools={len(facts['tools'])} fileRead={facts['fileRead']} network={facts['network']}")
    print(f"MSIX_PROTOTYPE checkpoint_v2 snapshotStatus={facts['snapshotStatus']} reason={facts['reason']} evidence_class={SNAPSHOT_EVIDENCE_CLASS}")
    print("MSIX_PROTOTYPE note=NO_SNAPSHOT is a negative behaviour; it does not prove a positive read of an exported snapshot")
    failed = evaluate(facts)
    for name in failed:
        print(f"MSIX_PROTOTYPE check_failed={name}")
    print(f"MSIX_PROTOTYPE result={'PASS' if not failed else 'FAIL'}")
    return 0 if not failed else 1


def facts_from(parsed, lines, all_json, timed_out, exit_code, stderr_bytes):
    by_id = {m.get("id"): m for m in parsed if isinstance(m, dict)}
    result = lambda i: by_id.get(i, {}).get("result", {}) if isinstance(by_id.get(i, {}).get("result", {}), dict) else {}
    status = result(3).get("structuredContent", {})
    v2 = result(4).get("structuredContent", {})
    caps = status.get("capabilities", {}) if isinstance(status, dict) else {}
    tools = result(2).get("tools", [])
    return {
        "timed_out": timed_out, "exit_code": exit_code, "all_json": all_json, "lines": lines, "stderr_bytes": stderr_bytes,
        "protocol": result(1).get("protocolVersion"),
        "tools": sorted(t.get("name") for t in tools if isinstance(t, dict)),
        "network": caps.get("network"), "fileRead": caps.get("fileRead"), "fileWrite": caps.get("fileWrite"),
        "snapshotStatus": v2.get("snapshotStatus") if isinstance(v2, dict) else None,
        "reason": v2.get("reason") if isinstance(v2, dict) else None,
    }


def evaluate(f):
    """Returns the names of the failed checks (empty = PASS). Pure: no process, no file. Every check is an EXACT value."""
    checks = {
        "no_timeout": f["timed_out"] is False,
        "lifecycle_exited_normally": f.get("lifecycle") == "EXITED_NORMALLY",
        "exit_code_0_after_input_closed": f["exit_code"] == 0,
        "stdout_only_json": f["all_json"] is True,
        "four_responses": f["lines"] == 4,
        "stderr_empty": f["stderr_bytes"] == 0,
        "protocol_exact": f["protocol"] == EXPECTED_PROTOCOL,
        "tool_names_exact": f["tools"] == EXPECTED_TOOLS,
        "network_none": f["network"] == "NONE_BY_DESIGN",
        "file_read_exact": f["fileRead"] == EXPECTED_FILE_READ,
        "file_write_none": f["fileWrite"] == "NONE_BY_DESIGN",
        "snapshot_result_exact": (f["snapshotStatus"], f["reason"]) == EXPECTED_SNAPSHOT,
    }
    return [name for name, ok in checks.items() if not ok]


def selftest():
    good = {"timed_out": False, "exit_code": 0, "all_json": True, "lines": 4, "stderr_bytes": 0, "protocol": EXPECTED_PROTOCOL,
            "tools": list(EXPECTED_TOOLS), "network": "NONE_BY_DESIGN", "fileRead": EXPECTED_FILE_READ, "fileWrite": "NONE_BY_DESIGN",
            "snapshotStatus": "NOT_ASSESSED", "reason": "NO_SNAPSHOT", "lifecycle": "EXITED_NORMALLY"}
    ok = evaluate(good) == []
    ok = ok and lifecycle_state(False, False, True) == "EXITED_NORMALLY"
    ok = ok and lifecycle_state(True, True, True) == "TIMEOUT_KILLED_EXIT_CONFIRMED"
    ok = ok and lifecycle_state(True, True, False) == "TIMEOUT_KILLED_EXIT_NOT_CONFIRMED"
    for key, bad in (("stderr_bytes", 1), ("protocol", "2025-11-25"), ("tools", EXPECTED_TOOLS[:-1]), ("fileRead", None),
                     ("snapshotStatus", "DESKTOP_REPORTED"), ("reason", "SNAPSHOT_LOCATION_UNAVAILABLE"), ("exit_code", 1), ("lines", 3),
                     ("lifecycle", "TIMEOUT_KILLED_EXIT_CONFIRMED"), ("lifecycle", "TIMEOUT_KILLED_EXIT_NOT_CONFIRMED"), ("lifecycle", None)):
        ok = ok and evaluate({**good, key: bad}) != []
    print(f"MSIX_PROTOTYPE selftest={'PASS' if ok else 'FAIL'}")
    return ok


if __name__ == "__main__":
    if len(sys.argv) == 2 and sys.argv[1] == "--selftest":
        sys.exit(0 if selftest() else 1)
    if len(sys.argv) == 2 and sys.argv[1] == "--probe":
        sys.exit(probe())
    if len(sys.argv) == 2:
        write_logos(sys.argv[1])
        sys.exit(0)
    sys.exit(2)
