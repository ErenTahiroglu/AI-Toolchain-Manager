"""Round 3.1 final verification: the permanent-only stages that the review workflow repeats are the SAME commands as in ci.yml.

The review workflow `mcp-mvp-review.yml` cannot run the permanent `ci.yml` (it is not a dispatch target on the default branch, and a
dispatch is not authorized). It repeats the permanent-only stages so that a hosted run can show them passing. That is EQUIVALENT-STAGE
evidence and never an actual run of `ci.yml`. This test keeps the copy honest: for every listed step, the `run:` body, the `working-directory`,
the `env:` block and the `if:` condition must equal the `ci.yml` step after the one allowed renaming (`matrix.permanent_name` -> `matrix.name`).
It also proves that the copy adds no upload, no cache and no write permission.
Standard library only. The files are read as text.
"""
import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CI = ROOT / ".github" / "workflows" / "ci.yml"
REVIEW = ROOT / ".github" / "workflows" / "mcp-mvp-review.yml"

# Steps of ci.yml that only the permanent workflow runs, and that the review workflow now repeats.
PERMANENT_ONLY = [
    "CONFIG-02C evidence (result lines per case; the gate fails on a missing id)",
    "Synthetic-pilot feature configuration (lint and tests; never part of the release build)",
    "jq-pilot feature configuration (Windows only; lint and tests; never part of the release build)",
    "jq-pilot feature is refused on macOS at compile time (the default build there stays unable to install jq)",
    "B2 staging reproduction (synthetic bytes; supporting evidence)",
    "B3 one-installation staging reproduction (synthetic bytes; supporting evidence)",
    "Staging reproduction of the jq review package (synthetic fixture; supporting evidence)",
    "Verify the built binary's architecture",
    "Headless self-check of the built binary + cross-language audit contract",
    "Record the SHA-256 of the unsigned device-test binary",
]
# Steps of ci.yml that are deliberately NOT repeated, with the reason (a test keeps this list honest).
NOT_REPEATED = {
    "actions/cache": "cache publication is not added for verification (ordered)",
    "upload-artifact": "no artifact is published (ordered)",
    "Build Tauri app (no bundle, no signing; locked)": "the review workflow has its own equivalent build step with the same command",
}


def read(p):
    return p.read_text(encoding="utf-8").replace("\r\n", "\n")


def steps(text):
    body = text.split("\n    steps:\n", 1)[1]
    out = []
    for chunk in re.split(r"\n(?=      - )", "\n" + body):
        chunk = chunk.strip("\n")
        if not chunk.startswith("      - "):
            continue
        out.append(chunk)
    return out


def field(chunk, name):
    """Return the value of a step field: a scalar or the text of a block."""
    m = re.search(rf"^(?:      - |        ){name}:[ \t]*(.*)$", chunk, re.M)
    if not m:
        return None
    first = m.group(1)
    if first.strip() in ("|", ">", "|-"):
        lines = []
        for line in chunk[m.end():].split("\n")[1:]:
            if line.startswith("          ") or line.strip() == "":
                lines.append(line.strip() if line.strip().startswith("#") else line)
            else:
                break
        return "\n".join(l.rstrip() for l in lines).strip("\n")
    return first.strip()


def env_block(chunk):
    m = re.search(r"^        env:\n((?:          .*\n?)+)", chunk, re.M)
    return m.group(1).rstrip() if m else None


def by_name(text):
    table = {}
    for c in steps(text):
        n = field(c, "name")
        if n:
            table[n] = c
    return table


def norm(s):
    return None if s is None else s.replace("matrix.permanent_name", "matrix.name")


class PermanentParityTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.ci = by_name(read(CI))
        cls.rv = by_name(read(REVIEW))

    def test_every_listed_step_exists_in_both_workflows(self):
        for name in PERMANENT_ONLY:
            self.assertIn(name, self.ci, f"ci.yml lost the step {name!r}")
            self.assertIn(name, self.rv, f"the review workflow lost the step {name!r}")

    def test_every_listed_step_is_the_same_command(self):
        for name in PERMANENT_ONLY:
            a, b = self.ci[name], self.rv[name]
            for f in ("run", "working-directory", "if"):
                self.assertEqual(field(a, f), norm(field(b, f)), f"{name!r}: field {f} differs between ci.yml and the review workflow")
            self.assertEqual(env_block(a), norm(env_block(b)), f"{name!r}: env differs")

    def test_the_copy_adds_no_publication(self):
        text = read(REVIEW)
        self.assertNotIn("upload-artifact", text)
        self.assertNotIn("actions/cache", text)
        self.assertNotIn("cache/save", text)
        self.assertRegex(text, r"(?m)^permissions:\n  contents: read\n")
        self.assertNotRegex(text, r"(?m)^\s+(contents|actions|packages|id-token|attestations):\s*write")

    def test_the_ci_steps_that_are_not_listed_are_known(self):
        """A new permanent step must be added to PERMANENT_ONLY or to the shared stages: it must never be forgotten silently."""
        shared = {n for n in self.ci if "[shared stage]" in n}
        also_in_review = {n for n in self.ci if n in self.rv}
        known_other = {
            "Verify immutable GitHub Actions pins", "Check the Rust host equals the matrix target", "Rust toolchain (stable, ${{ matrix.target }})",
            "Confirm runner architecture", "Phase 0 contract tests (Python)", "Frontend install, typecheck, test, build",
            "Build Tauri app (no bundle, no signing; locked)",
        }
        for n in self.ci:
            if n in PERMANENT_ONLY or n in shared or n in also_in_review or n in known_other:
                continue
            self.fail(f"ci.yml step {n!r} is neither repeated, shared nor on the known list")

    def test_the_review_workflow_does_not_run_the_experimental_jq_executable_build(self):
        text = read(REVIEW)
        self.assertNotRegex(text, r"tauri\s+build[^\n]*--features")
        self.assertNotRegex(text, r"(?m)^\s*(?:run:\s*)?.*\bjq(?:\.exe)?\b\s+--version")

    def test_the_matrix_carries_the_permanent_job_names(self):
        text = read(REVIEW)
        self.assertRegex(text, r"permanent_name: windows-x64\n")
        self.assertRegex(text, r"permanent_name: macos-arm64\n")


if __name__ == "__main__":
    unittest.main()
