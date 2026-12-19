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


if __name__ == "__main__":
    unittest.main()
