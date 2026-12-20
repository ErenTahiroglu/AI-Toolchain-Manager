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
        default, synth = string("IGNORED_DEFAULT"), string("IGNORED_SYNTH")
        self.assertEqual(len(default), len(set(default)), "a repeated name in the default list")
        self.assertEqual(len(synth), len(set(synth)), "a repeated name in the synthetic list")
        self.assertTrue(set(default) <= set(synth), "the default list is a subset of the synthetic list")
        self.assertEqual(synth and set(synth), ignored, "the longest list is exactly the ignored tests that exist in the source")
        # R31-05: the source has each of them ONCE (multiplicity), so one execution per feature set is what the gate expects
        found = [n for n, attr_list in definitions(mcp_rust()).items() for a in attr_list if is_ignored(a)]
        self.assertEqual(sorted(found), sorted(synth))
        self.assertIn("expect_ignored_exact", SCRIPT[SCRIPT.index("stage_mcp()"):SCRIPT.index("stage_mcp_evidence()")])
        self.assertNotIn("expect_ignored ", SCRIPT.replace("expect_ignored_exact", ""), "the unique-name gate is gone")


def run_gate(log_lines, expected):
    """R31-05: runs the REAL `expect_ignored_exact` of tools/ci_verify.sh in bash against a fake test log. Returns (exit code, stderr)."""
    import shutil
    import subprocess
    import tempfile
    bash = shutil.which("bash")
    if not bash:
        raise unittest.SkipTest("bash is not available")
    start = SCRIPT.index("fail() {")
    fns = SCRIPT[start:SCRIPT.index("# Features that the MCP crate")] + SCRIPT[SCRIPT.index("expect_ignored_exact() {"):SCRIPT.index("suite_total() {")]
    with tempfile.TemporaryDirectory() as d:
        log = Path(d) / "t.log"
        log.write_text("\n".join(log_lines) + "\n", encoding="utf-8")
        script = "set -euo pipefail\n" + fns + f'expect_ignored_exact "{log.as_posix()}" test "{expected}"\n'
        p = subprocess.run([bash, "-c", script], capture_output=True, text=True)
        return p.returncode, p.stderr


def ign(name, reason="x"):
    return f"test {name} ... ignored, {reason}"


class IgnoredGateBehavior(unittest.TestCase):
    """R31-05: negative and positive controls of the exact ignored-test accounting (the gate the four MCP feature sets and the desktop crate use)."""

    OK = ["test a ... ok", ign("alpha"), ign("module::beta")]

    def test_the_correct_multiset_passes_in_any_order(self):
        self.assertEqual(run_gate(self.OK, "beta alpha")[0], 0)

    def test_an_unexpected_duplicate_is_rejected(self):
        self.assertNotEqual(run_gate(self.OK + [ign("alpha")], "alpha beta")[0], 0)

    def test_a_missing_expected_ignored_test_is_rejected(self):
        self.assertNotEqual(run_gate([ign("alpha")], "alpha beta")[0], 0)

    def test_a_different_ignored_test_is_rejected(self):
        self.assertNotEqual(run_gate([ign("alpha"), ign("gamma")], "alpha beta")[0], 0)

    def test_a_name_that_is_expected_twice_must_run_twice(self):
        self.assertEqual(run_gate([ign("alpha"), ign("alpha")], "alpha alpha")[0], 0)
        self.assertNotEqual(run_gate([ign("alpha")], "alpha alpha")[0], 0)

    def test_no_ignored_test_at_all_is_accepted_only_for_an_empty_list(self):
        self.assertNotEqual(run_gate(["test a ... ok"], "alpha")[0], 0)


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
        self.assertEqual(len(found), 6, "the count is exact, with multiplicity")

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
        e2e_part = SCRIPT[SCRIPT.index("stage_e2e()"):]
        for n in string("DESK_IGNORED_E2E"):
            self.assertIn(n, e2e_part, f"{n} is an E2E test: the e2e stage must run it")
        for n in string("DESK_IGNORED_HELPER"):
            self.assertNotIn(n, e2e_part)
        for n in string("DESK_IGNORED_E2E"):
            body = next(b for b in all_rust().values() if f"fn {n}(" in b)
            self.assertIn("CI end-to-end step only", body[body.index(f"fn {n}(") - 300:body.index(f"fn {n}(")])

    def test_r31_01_the_e2e_stage_binds_the_runner_root_and_never_removes_it(self):
        """R3.3 (R31-01): the root is CREATED by the native test setup (the shell creates nothing) and bound to the native identities it
        captured; the script has no recursive cleanup."""
        stage = SCRIPT[SCRIPT.index("stage_e2e() {"):SCRIPT.index("e2e_chain() {")]
        for banned in ("rm -rf", "rm -r ", "rm -fr", "removed=true", "Remove-Item", "root_id=", "$root_id", "stat -c", "stat -f", "ls -di"):
            self.assertNotIn(banned, stage, f"the stage must not contain `{banned}` (no recursive cleanup, no inode-only identity)")
        # step 0 runs the bind test BEFORE the chain, and the final check runs AFTER it; the pin lives outside the root
        self.assertLess(stage.index("e2e_bind_disposable_root"), stage.index("e2e_chain "))
        self.assertLess(stage.index("e2e_chain "), stage.index("e2e_root_is_still_the_bound_root"))
        self.assertIn('local pin="$out/root.pin"', stage)
        self.assertIn("ATM_E2E_ROOT_PIN", stage)
        # the honest report: created, identity captured, writes completed, retained for the runner, no application-directed deletion
        final = [l for l in stage.splitlines() if l.strip().startswith('echo "E2E_CHAIN_OK')]
        self.assertEqual(len(final), 1)
        for token in ("created_by=native_test_setup", "identity_captured=true", "app_identity_captured=true", "bound_handles=true",
                      "writes_completed=true", "retained_for_runner_disposal=true", "application_directed_recursive_deletion=none"):
            self.assertIn(token, final[0])
        self.assertNotIn("removed", final[0])
        # a failed final check fails the stage and the root stays
        self.assertIn("E2E_ROOT_NOT_STILL_BOUND root=retained", stage)

    def test_r31_01_the_bind_and_final_tests_print_the_exact_markers_the_stage_requires(self):
        src = "\n".join(all_rust().values())
        stage = SCRIPT[SCRIPT.index("stage_e2e() {"):SCRIPT.index("e2e_chain() {")]
        for marker in ("E2E_FIXTURE_CREATED created_by=native_test_setup create_only=true root_identity_captured=true app_identity_captured=true identity=native",
                       "E2E_FIXTURE_STILL_BOUND root_identity=unchanged app_identity=unchanged retained_for_runner_disposal=true application_directed_deletion=none"):
            self.assertIn(marker, src, "the test prints the marker")
            self.assertIn(marker, stage, "the stage requires the marker")

    def test_r33_the_shell_does_not_create_the_root_and_the_pin_format_matches_on_both_sides(self):
        """R3.3 (R31-01): the stage refuses an existing root and does not create it; the pin layout of the writer (`src-tauri`) equals the layout
        of the reader (`atm-mcp` tests). A different header or line layout on one side would make every hosted positive read fail."""
        stage = SCRIPT[SCRIPT.index("stage_e2e() {"):SCRIPT.index("e2e_chain() {")]
        self.assertIn('[ ! -e "$root" ]', stage)
        for banned in ('mkdir "$root"', "mkdir -p \"$root\"", 'mkdir "$ATM_E2E_DISPOSABLE_ROOT"', "New-Item"):
            self.assertNotIn(banned, stage)
        guard = text(ROOT / "src-tauri" / "src" / "e2e_guard.rs")
        reader = text(ROOT / "atm-mcp" / "tests" / "common" / "fixture_pin.rs")
        w = re.search(r'const PIN_HEADER: &str = "([^"]+)";', guard)
        r = re.search(r'pub const PIN_HEADER: &str = "([^"]+)";', reader)
        self.assertTrue(w and r and w.group(1) == r.group(1) == "atm-e2e-fixture-pin-v2", (w, r))
        # the writer prints root= and app= lines of 16 + 16 lower-case hex digits; the reader parses exactly that
        self.assertIn('"{PIN_HEADER}\\nroot={:016x}:{:016x}\\napp={:016x}:{:016x}\\n"', guard)
        for needle in ('strip_prefix("root=")', 'strip_prefix("app=")', "s.len() == 16", "lines.len() != 3"):
            self.assertIn(needle, reader)
            self.assertIn(needle, guard)
        # the identity forms agree: Windows volume serial + 64-bit file index (BY_HANDLE_FILE_INFORMATION), macOS st_dev + st_ino
        snap = text(ROOT / "atm-mcp" / "src" / "snapshot_reader.rs")
        self.assertIn("u64::from(i.volume_serial), object: (u64::from(i.index_high) << 32) | u64::from(i.index_low)", snap)
        self.assertIn("FolderId { volume: m.dev(), object: m.ino() }", snap)
        fs_win = text(ROOT / "src-tauri" / "src" / "managed_fs_windows.rs")
        self.assertIn("volume: u64::from(info.dwVolumeSerialNumber),", fs_win)
        self.assertIn("object: (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),", fs_win)
        fs_unix = text(ROOT / "src-tauri" / "src" / "managed_fs_unix.rs")
        self.assertIn("Identity { volume: st.st_dev as u64, object: st.st_ino as u64 }", fs_unix)

    def test_the_desktop_stage_calls_the_gates(self):
        stage = SCRIPT[SCRIPT.index("stage_desktop()"):SCRIPT.index("stage_mcp()")]
        for needle in ('require_ok "$LOG/desktop-tests.log" "${DESK_REQUIRED_ALL[@]}"', "expect_ignored_exact", "DESKTOP_CRITICAL_TESTS_OK"):
            self.assertIn(needle, stage)
        exact = SCRIPT[SCRIPT.index("expect_ignored_exact() {"):SCRIPT.index("suite_total() {")]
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
