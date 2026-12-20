"""CR-07: the MSIX prototype probe has an exact pass predicate, and its workflow step cleans up the whole lifecycle and fails on a failed cleanup.

These are source and unit checks. The real package, certificate and key lifecycle runs only on a GitHub-hosted Windows runner (NOT_RUN here).
"""
import pathlib
import subprocess
import sys
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
PROBE = ROOT / ".github" / "msix-prototype" / "probe.py"
WORKFLOW = ROOT / ".github" / "workflows" / "mcp-mvp-review.yml"


class MsixProbeContract(unittest.TestCase):
    def test_the_pass_predicate_selftest_passes(self):
        out = subprocess.run([sys.executable, "-I", str(PROBE), "--selftest"], capture_output=True, text=True, timeout=60)
        self.assertEqual(out.returncode, 0, out.stdout + out.stderr)
        self.assertIn("selftest=PASS", out.stdout)

    def test_the_predicate_requires_exact_values_not_counts(self):
        text = PROBE.read_text(encoding="utf-8")
        for needle in ("stderr_empty", "protocol_exact", "tool_names_exact", "file_read_exact", "snapshot_result_exact"):
            self.assertIn(needle, text)
        self.assertNotIn("len(tools) == 7", text, "the default build has six tools")
        self.assertNotIn('("DESKTOP_REPORTED", "NOT_ASSESSED")', text, "NOT_ASSESSED must not pass as an alternative")

    def test_the_workflow_cleans_the_whole_lifecycle_and_fails_on_a_failed_cleanup(self):
        text = WORKFLOW.read_text(encoding="utf-8")
        start = text.index("Phase 7 MSIX prototype")
        step = text[start:text.index("Existing Python contract checks")]
        for needle in ("id: msix", "$cngKey.Delete()", "key_file_present", "owned_file_present", "Remove-Item -Recurse -Force -ErrorAction Stop $work",
                       "-not $cleanupOk", "exit 1"):
            self.assertIn(needle, step)
        self.assertNotIn("SilentlyContinue \"Cert:", step, "no silent removal of a certificate entry")
        self.assertIn("steps.msix.outcome", text, "the final step must read the outcome of the prototype step")
        # certificate creation happens inside the try block, after the cleanup variables are defined
        self.assertLess(step.index("$cleanupOk = $false"), step.index("New-SelfSignedCertificate"))
        self.assertLess(step.index("try {"), step.index("New-SelfSignedCertificate"))

    # ---- R2-10: exact lifecycle ownership -------------------------------------------------------------------------------------------------
    def _step(self):
        text = WORKFLOW.read_text(encoding="utf-8")
        start = text.index("Phase 7 MSIX prototype")
        return text[start:text.index("Existing Python contract checks")]

    def test_r2_10_the_work_folder_is_fresh_and_a_pre_existing_one_is_refused_and_never_removed(self):
        step = self._step()
        self.assertIn("$env:GITHUB_RUN_ID", step)
        self.assertIn("[guid]::NewGuid()", step.split("$work = ")[1].split("\n")[0], "the folder name is unique to this run")
        self.assertIn("if (Test-Path $work)", step)
        self.assertIn("$workCreated = $true", step)
        self.assertLess(step.index("if (Test-Path $work)"), step.index("New-Item -ItemType Directory"))
        self.assertIn("if ($workCreated)", step, "the cleanup removes the work folder only if this step created it")
        removals = [l for l in step.splitlines() if "Remove-Item -Recurse -Force -ErrorAction Stop $work" in l]
        self.assertEqual(len(removals), 1)
        self.assertIn("if ($workCreated)", removals[0], "the one removal of the work folder is guarded by the creation flag")

    def test_r2_10_a_pre_existing_package_is_refused_and_only_the_recorded_full_name_is_removed(self):
        step = self._step()
        self.assertIn("Get-PackageFacts $expected.Name", step)
        before = step[:step.index("Add-AppxPackage -Path $msix")]
        self.assertIn("a package with this name already exists", before)
        self.assertIn("$preExisting", before)
        self.assertIn("$fullName = $verdict.remove", step)
        self.assertIn("PackageFullName", step)
        self.assertIn("Remove-AppxPackage -Package $fullName", step)
        cleanup = step[step.index("} finally {"):]
        self.assertNotIn("$owned | Remove-AppxPackage", cleanup, "no removal by the broad name filter")
        self.assertIn("package_present_by_full_name", cleanup)

    def test_the_verdict_request_drops_null_entries_and_the_cleanup_checks_are_guarded(self):
        step = self._step()
        self.assertIn("preExisting = @($Pre | Where-Object { $_ })", step)
        self.assertIn("installed = @($Installed | Where-Object { $_ })", step)
        self.assertIn("@($installed).Count", step)
        self.assertIn("package_verify_failed", step)

    def test_r31_04_ownership_comes_from_the_generated_package_and_never_from_a_late_name_and_publisher_match(self):
        step = self._step()
        # the expected identity is read from the generated package BEFORE the certificate is imported and before the install
        self.assertLess(step.index("ownership.py expected $msix"), step.index("Add-AppxPackage -Path $msix"))
        self.assertLess(step.index("ownership.py expected $msix"), step.index("Import-Certificate"))
        self.assertLess(step.index("$pre = Get-PackageFacts"), step.index("Add-AppxPackage -Path $msix"))
        # the removable full name exists only after an OURS verdict
        self.assertIn("if ($verdict.verdict -ne 'OURS') { throw", step)
        self.assertLess(step.index("if ($verdict.verdict -ne 'OURS')"), step.index("$fullName = $verdict.remove"))
        # the old late match is gone, and an unproven package is reported, not removed
        self.assertNotIn("$late", step)
        self.assertNotIn("Where-Object { $_.Publisher -eq $subject }", step)
        cleanup = step[step.index("} finally {"):]
        self.assertIn("package_ambiguous_not_removed", cleanup)
        self.assertLess(cleanup.index("package_ambiguous_not_removed"), cleanup.index("Remove-AppxPackage -Package $fullName"))
        # a partial install must carry installSucceeded=false into the verdict
        self.assertIn("$installOk = $true", step)
        self.assertLess(step.index("Add-AppxPackage -Path $msix"), step.index("$installOk = $true"))

    def test_r2_10_the_post_kill_wait_is_bounded_and_the_lifecycle_states_are_distinct(self):
        text = PROBE.read_text(encoding="utf-8")
        self.assertNotIn("proc.kill()\n        out, err = proc.communicate()\n", text, "the post-kill communicate must have a timeout")
        for needle in ("KILL_WAIT_SECONDS", "EXITED_NORMALLY", "TIMEOUT_KILLED_EXIT_CONFIRMED", "TIMEOUT_KILLED_EXIT_NOT_CONFIRMED", "exit_confirmed"):
            self.assertIn(needle, text)
        out = subprocess.run([sys.executable, "-I", str(PROBE), "--selftest"], capture_output=True, text=True, timeout=60)
        self.assertEqual(out.returncode, 0, out.stdout)

    def test_r2_10_the_lifecycle_states_decide_the_result(self):
        import importlib.util
        spec = importlib.util.spec_from_file_location("probe", PROBE)
        probe = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(probe)
        good = {"timed_out": False, "exit_code": 0, "all_json": True, "lines": 4, "stderr_bytes": 0, "protocol": probe.EXPECTED_PROTOCOL,
                "tools": list(probe.EXPECTED_TOOLS), "network": "NONE_BY_DESIGN", "fileRead": probe.EXPECTED_FILE_READ, "fileWrite": "NONE_BY_DESIGN",
                "snapshotStatus": "NOT_ASSESSED", "reason": "NO_SNAPSHOT", "lifecycle": "EXITED_NORMALLY"}
        self.assertEqual(probe.evaluate(good), [])
        for state in ("TIMEOUT_KILLED_EXIT_CONFIRMED", "TIMEOUT_KILLED_EXIT_NOT_CONFIRMED"):
            self.assertIn("lifecycle_exited_normally", probe.evaluate({**good, "lifecycle": state, "timed_out": True}), state)
        self.assertEqual(probe.lifecycle_state(timed_out=False, killed=False, exit_confirmed=True), "EXITED_NORMALLY")
        self.assertEqual(probe.lifecycle_state(timed_out=True, killed=True, exit_confirmed=True), "TIMEOUT_KILLED_EXIT_CONFIRMED")
        self.assertEqual(probe.lifecycle_state(timed_out=True, killed=True, exit_confirmed=False), "TIMEOUT_KILLED_EXIT_NOT_CONFIRMED")

    def test_r2_10_a_real_hung_process_is_killed_and_the_wait_is_bounded(self):
        import importlib.util
        import time
        spec = importlib.util.spec_from_file_location("probe_run", PROBE)
        probe = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(probe)
        sleeper = [sys.executable, "-I", "-c", "import time; time.sleep(120)"]
        started = time.monotonic()
        out, err, rc, timed_out, killed, confirmed = probe.run_bounded(sleeper, b"", wait=1, kill_wait=10)
        self.assertLess(time.monotonic() - started, 30, "the whole call is bounded")
        self.assertTrue(timed_out and killed and confirmed)
        self.assertEqual(probe.lifecycle_state(timed_out, killed, confirmed), "TIMEOUT_KILLED_EXIT_CONFIRMED")
        self.assertIsNotNone(rc, "the process is gone")
        out, err, rc, timed_out, killed, confirmed = probe.run_bounded([sys.executable, "-I", "-c", "print(1)"], b"", wait=30, kill_wait=1)
        self.assertEqual((timed_out, killed, confirmed, rc), (False, False, True, 0))

    def test_r2_10_no_snapshot_is_labelled_as_negative_behaviour_not_as_a_read(self):
        text = PROBE.read_text(encoding="utf-8")
        self.assertIn("NEGATIVE_BEHAVIOUR", text)
        self.assertIn("does not prove a positive read", text)
        self.assertEqual(text.count('EXPECTED_FILE_READ = "ONE_FIXED_EVIDENCE_FILE_READ_ONLY"'), 1, "R2-06: the default build reads one fixed file")


if __name__ == "__main__":
    unittest.main()
