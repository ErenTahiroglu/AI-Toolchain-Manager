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


def mcp_rust():
    return {p: text(p) for p in (ROOT / "atm-mcp").rglob("*.rs") if "target" not in p.parts}


FN_WITH_ATTRS = re.compile(r"((?:[ \t]*#\[[^\n]*\][ \t]*\n|[ \t]*//[^\n]*\n)*)[ \t]*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn (\w+)\(")


def definitions(sources):
    """C9: every `fn name(` with its contiguous attribute block (comment lines between attributes are allowed). {name: [attrs, ...]}"""
    found = {}
    for body in sources.values():
        for m in FN_WITH_ATTRS.finditer(body):
            attrs = "\n".join(l.strip() for l in m.group(1).splitlines() if l.strip().startswith("#["))
            found.setdefault(m.group(2), []).append(attrs)
    return found


def is_test(attrs):
    return re.search(r"#\[(?:\w+::)*test\b", attrs) is not None


def is_ignored(attrs):
    return re.search(r"#\[ignore\b", attrs) is not None or re.search(r"cfg_attr\([^\]]*\bignore\b", attrs) is not None


def os_specific(attrs):
    return re.search(r"cfg(?:_attr)?\([^\]]*\b(?:windows|unix|macos|target_os|target_family)\b", attrs) is not None


class McpGates(unittest.TestCase):
    def test_every_round_3_mcp_test_name_is_defined_in_the_source(self):
        defs = definitions(mcp_rust())
        for group in ("REQUIRED_EVERY", "REQUIRED_WINDOWS", "REQUIRED_SUP"):
            names = array(group)
            self.assertEqual(len(names), len(set(names)), f"{group} has a duplicate")
            for n in names:
                self.assertIn(n, defs, f"{group}: no function named {n}")
                # C9 (round 3.1): the name must be a real test (a helper or a comment with that name would not run), defined once
                self.assertEqual(len(defs[n]), 1, f"{group}: {n} is defined {len(defs[n])} times")
                self.assertTrue(is_test(defs[n][0]), f"{group}: {n} is not marked #[test]")
                self.assertFalse(is_ignored(defs[n][0]), f"{group}: {n} is ignored, so the gate could never see it pass")

    def test_the_os_specific_mcp_names_are_gated_and_the_every_list_is_not(self):
        defs = definitions(mcp_rust())
        for n in array("REQUIRED_EVERY"):
            self.assertFalse(os_specific(defs[n][0]), f"{n} is listed for every OS but has an OS-specific cfg")
        for n in array("REQUIRED_WINDOWS"):
            self.assertIn("#[cfg(windows)]", defs[n][0], f"{n} is listed for Windows only but is not behind cfg(windows)")

    def test_the_mcp_ignored_lists_equal_the_ignored_tests_of_the_source(self):
        ignored = {n for n, attr_list in definitions(mcp_rust()).items() for a in attr_list if is_ignored(a)}
        default, synth = set(string("IGNORED_DEFAULT")), set(string("IGNORED_SYNTH"))
        self.assertTrue(default <= synth, "the default list is a subset of the synthetic list")
        self.assertEqual(synth, ignored, "the longest list is exactly the ignored tests that exist in the source")


class DesktopGates(unittest.TestCase):
    def test_every_required_desktop_test_is_defined_in_the_source(self):
        defs = definitions(all_rust())
        for group in ("DESK_REQUIRED_ALL", "DESK_REQUIRED_WINDOWS", "DESK_REQUIRED_NOT_WINDOWS", "DESK_REQUIRED_MACOS"):
            names = array(group)
            self.assertTrue(names, group)
            self.assertEqual(len(names), len(set(names)), f"{group} has a duplicate")
            for n in names:
                self.assertIn(n, defs, f"{group}: no function named {n}")
                # C9 (round 3.1): a real, non-ignored test, defined exactly once (a second definition could hide a cfg-gated copy)
                self.assertEqual(len(defs[n]), 1, f"{group}: {n} is defined {len(defs[n])} times")
                self.assertTrue(is_test(defs[n][0]), f"{group}: {n} is not marked #[test]")
                self.assertFalse(is_ignored(defs[n][0]), f"{group}: {n} is ignored")

    def test_the_os_specific_names_sit_behind_the_matching_cfg(self):
        defs = definitions(all_rust())
        for n in array("DESK_REQUIRED_WINDOWS"):
            self.assertIn("cfg(windows)", defs[n][0], n)
        for n in array("DESK_REQUIRED_MACOS"):
            self.assertIn('target_os = "macos"', defs[n][0], n)
        for n in array("DESK_REQUIRED_NOT_WINDOWS"):
            self.assertIn("cfg(not(windows))", defs[n][0], n)
        for n in array("DESK_REQUIRED_ALL"):
            # C9: ANY OS condition on an all-OS name is wrong (windows, unix, macos, target_os, target_family), not only `cfg(windows)`
            self.assertFalse(os_specific(defs[n][0]), f"{n} is OS-specific but listed for all")

    def test_the_ignored_tests_of_the_crate_are_exactly_the_two_listed_classes(self):
        # C9: parsed from the attribute block of each function (`#[ignore]`, `#[ignore = ".."]`, `cfg_attr(.., ignore)`), in any order
        found = [n for n, attr_list in definitions(all_rust()).items() for a in attr_list if is_ignored(a)]
        listed = string("DESK_IGNORED_E2E") + string("DESK_IGNORED_HELPER")
        self.assertEqual(sorted(found), sorted(listed))
        self.assertEqual(len(found), 4, "the count is exact, with multiplicity")

    def test_the_attribute_parser_sees_the_forms_it_is_meant_to_see(self):
        sample = {
            Path("a.rs"): (
                "#[test]\n#[ignore = \"x\"]\nfn one() {}\n"
                "#[ignore]\n#[test]\nfn two() {}\n"
                "#[cfg_attr(windows, ignore)]\n#[test]\nfn three() {}\n"
                "// a comment\n#[test]\n#[cfg(windows)]\nfn four() {}\n"
                "fn five() {}\n"
            )
        }
        d = definitions(sample)
        self.assertTrue(is_ignored(d["one"][0]) and is_test(d["one"][0]))
        self.assertTrue(is_ignored(d["two"][0]) and is_test(d["two"][0]))
        self.assertTrue(is_ignored(d["three"][0]) and os_specific(d["three"][0]))
        self.assertTrue(is_test(d["four"][0]) and os_specific(d["four"][0]) and not is_ignored(d["four"][0]))
        self.assertFalse(is_test(d["five"][0]))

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
