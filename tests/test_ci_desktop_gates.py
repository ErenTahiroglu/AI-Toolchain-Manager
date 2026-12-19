"""R2-09: the desktop stage of tools/ci_verify.sh names its critical tests and its ignored tests exactly.

These tests read the script and the Rust sources as text. They cannot run the desktop suite (it is built only on the hosted runners);
they prove that every name the gate demands exists in the source, that the ignored tests of the crate are exactly the two classes the
gate lists, and that both workflows reach the same stage and pass `--locked` to the Tauri runner.
"""
import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SRC = ROOT / "src-tauri" / "src"


def text(p):
    return Path(p).read_text(encoding="utf-8").replace("\r\n", "\n")


SCRIPT = text(ROOT / "tools" / "ci_verify.sh")


def array(name):
    m = re.search(rf"^{name}=\(\n(.*?)\n\)", SCRIPT, re.S | re.M)
    assert m, name
    return [l.strip() for l in m.group(1).splitlines() if l.strip()]


def string(name):
    m = re.search(rf'^{name}="([^"]*)"', SCRIPT, re.M)
    assert m, name
    return m.group(1).split()


def all_rust():
    return {p: text(p) for p in SRC.rglob("*.rs")}


class McpGates(unittest.TestCase):
    def test_every_round_3_mcp_test_name_is_defined_in_the_source(self):
        sources = "\n".join(text(p) for p in (ROOT / "atm-mcp").rglob("*.rs") if "target" not in p.parts)
        for group in ("REQUIRED_EVERY", "REQUIRED_WINDOWS", "REQUIRED_SUP"):
            for n in array(group):
                self.assertRegex(sources, rf"\bfn {n}\(", f"{group}: no test named {n}")


class DesktopGates(unittest.TestCase):
    def test_every_required_desktop_test_is_defined_in_the_source(self):
        sources = "\n".join(all_rust().values())
        for group in ("DESK_REQUIRED_ALL", "DESK_REQUIRED_WINDOWS", "DESK_REQUIRED_NOT_WINDOWS", "DESK_REQUIRED_MACOS"):
            names = array(group)
            self.assertTrue(names, group)
            self.assertEqual(len(names), len(set(names)), f"{group} has a duplicate")
            for n in names:
                self.assertRegex(sources, rf"\bfn {n}\(", f"{group}: no test named {n}")

    def test_the_os_specific_names_sit_behind_the_matching_cfg(self):
        def cfg_before(name):
            for body in all_rust().values():
                m = re.search(rf"((?:#\[[^\n]*\]\n)+)\s*fn {name}\(", body)
                if m:
                    return m.group(1)
            return None
        for n in array("DESK_REQUIRED_WINDOWS"):
            self.assertIn("cfg(windows)", cfg_before(n) or "", n)
        for n in array("DESK_REQUIRED_MACOS"):
            self.assertIn('target_os = "macos"', cfg_before(n) or "", n)
        for n in array("DESK_REQUIRED_NOT_WINDOWS"):
            self.assertIn("cfg(not(windows))", cfg_before(n) or "", n)
        for n in array("DESK_REQUIRED_ALL"):
            self.assertNotIn("cfg(windows)", cfg_before(n) or "", f"{n} is OS-specific but listed for all")

    def test_the_ignored_tests_of_the_crate_are_exactly_the_two_listed_classes(self):
        found = []
        for body in all_rust().values():
            for m in re.finditer(r"#\[ignore[^\]]*\]\n(?:\s*#\[[^\n]*\]\n)*\s*fn (\w+)\(", body):
                found.append(m.group(1))
        listed = string("DESK_IGNORED_E2E") + string("DESK_IGNORED_HELPER")
        self.assertEqual(sorted(found), sorted(listed))
        self.assertEqual(len(found), 4, "the count is exact, with multiplicity")

    def test_the_e2e_class_is_run_by_the_e2e_stage_and_the_helper_class_is_not(self):
        e2e_part = SCRIPT[SCRIPT.index("e2e_chain()"):]
        for n in string("DESK_IGNORED_E2E"):
            self.assertIn(n, e2e_part, f"{n} is an E2E test: the e2e stage must run it")
        for n in string("DESK_IGNORED_HELPER"):
            self.assertNotIn(n, e2e_part)
        for n in string("DESK_IGNORED_E2E"):
            body = next(b for b in all_rust().values() if f"fn {n}(" in b)
            self.assertIn("CI end-to-end step only", body[body.index(f"fn {n}(") - 300:body.index(f"fn {n}(")])

    def test_the_desktop_stage_calls_the_gates(self):
        stage = SCRIPT[SCRIPT.index("stage_desktop()"):SCRIPT.index("stage_mcp()")]
        for needle in ('require_ok "$LOG/desktop-tests.log" "${DESK_REQUIRED_ALL[@]}"', "expect_ignored_exact", "DESKTOP_CRITICAL_TESTS_OK"):
            self.assertIn(needle, stage)
        exact = SCRIPT[SCRIPT.index("expect_ignored_exact() {"):SCRIPT.index("expect_ignored() {")]
        self.assertNotIn("sort -u", exact, "the exact check keeps multiplicity")

    def test_both_workflows_use_the_one_desktop_stage_and_pass_locked_to_the_tauri_runner(self):
        ci = text(ROOT / ".github" / "workflows" / "ci.yml")
        review = text(ROOT / ".github" / "workflows" / "mcp-mvp-review.yml")
        self.assertIn("bash tools/ci_verify.sh desktop", ci)
        self.assertIn("bash tools/ci_verify.sh desktop", review)
        self.assertIn("npx tauri build --no-bundle --target ${{ matrix.target }} -- --locked", ci)
        self.assertIn('npx tauri build --no-bundle --target "$TARGET" -- --locked', review)
        for body in (ci, review):
            for line in body.splitlines():
                if "tauri build" in line and not line.lstrip().startswith("#"):
                    self.assertIn("-- --locked", line)


if __name__ == "__main__":
    unittest.main()
