# MSIX prototype: exact lifecycle ownership (round 3, R2-10)

Status: written 2026-12-20. The hosted-run result for the exact SHA is in the handoff. The MSIX prototype is a CI-only, throw-away,
self-signed package on a GitHub-hosted Windows runner. It is NOT distribution, NOT Store identity, and NOT a real host test.

## What changed

- Fresh owned work folder. The folder name holds the run id and a random part. A folder that already exists is refused and is never
  removed. The cleanup removes the work folder only if this step created it (`$workCreated`).
- Pre-existing package refused. Before `Add-AppxPackage`, a package with the identity `ATM.McpPrototype` that already exists stops the step
  (`$preExisting`). It is not used, not replaced and not removed. The cleanup reports `pre_existing_package_left_untouched`, so the job fails
  honestly instead of hiding the condition.
- Exact package full name. After the install the step requires exactly one package of that name, records its `PackageFullName`, and the
  cleanup runs `Remove-AppxPackage -Package <that full name>` only. It then checks by full name that the package is gone
  (`package_present_by_full_name`). A match found only in the cleanup counts as ours only if the pre-check proved that none existed before.
- Bounded wait after kill. `probe.py` runs the alias through `run_bounded`: a wait of 60 s, then `kill`, then a wait of 10 s
  (`KILL_WAIT_SECONDS`). The wait after the kill can no longer block the job.
- Three distinct lifecycle states are printed and judged: `EXITED_NORMALLY`, `TIMEOUT_KILLED_EXIT_CONFIRMED`,
  `TIMEOUT_KILLED_EXIT_NOT_CONFIRMED`. Only the first can pass. A timeout fails the probe even when the exit is confirmed.
- NO_SNAPSHOT is labelled `NEGATIVE_BEHAVIOUR`: the packaged server started through its alias, answered over the pipes, and found no export
  file. This does NOT prove a positive read of an exported snapshot. The probe places no export in the package context.
- The expected `fileRead` value follows R2-06: `ONE_FIXED_EVIDENCE_FILE_READ_ONLY` (the default build).

## Evidence and limits

- Local: `tests/test_msix_probe_contract.py` (source-backed contract tests, including a real process that sleeps, is killed, and is confirmed
  gone within a bound). The PowerShell step was parsed with the PowerShell parser: 0 errors. It was NOT run locally: it installs a package and a
  certificate, which this order forbids on this computer.
- Hosted: the step runs only on the review workflow on a GitHub-hosted Windows runner. Its result for the exact SHA is in the handoff.
- The kill acts on the alias process. A grandchild that outlives it is not independently observed. The bounded wait ends when the pipes close.
- The probe proves nothing about a real MCP host, a Store package, signing trust on a user computer, or an upgrade path.
