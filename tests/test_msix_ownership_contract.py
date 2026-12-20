"""R31-04: package ownership decision of the hosted MSIX prototype (.github/msix-prototype/ownership.py). Standard library only."""
import importlib.util
import io
import json
import unittest
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
spec = importlib.util.spec_from_file_location("ownership", ROOT / ".github" / "msix-prototype" / "ownership.py")
own = importlib.util.module_from_spec(spec)
spec.loader.exec_module(own)

EXPECTED = {"Name": "ATM.McpPrototype", "Publisher": "CN=ATM MCP Prototype", "Version": "0.2.0.0", "Architecture": "x64"}
FULL = "ATM.McpPrototype_0.2.0.0_x64__abcdefghjk123"


def pkg(**over):
    p = {"Name": "ATM.McpPrototype", "Publisher": "CN=ATM MCP Prototype", "Version": "0.2.0.0", "Architecture": "X64", "ResourceId": "", "PackageFullName": FULL}
    p.update(over)
    return p


def decide(pre=(), attempted=True, ok=True, installed=()):
    return own.classify({"expected": EXPECTED, "preExisting": list(pre), "attempted": attempted, "installSucceeded": ok, "installed": list(installed)})


class Ownership(unittest.TestCase):
    def test_an_exact_successful_installation_is_ours_and_names_the_full_name(self):
        v = decide(installed=[pkg()])
        self.assertEqual((v["verdict"], v["remove"]), ("OURS", FULL))

    def test_a_pre_existing_package_is_refused_and_never_removable(self):
        v = decide(pre=[pkg()], attempted=False, ok=False)
        self.assertEqual((v["verdict"], v["remove"]), ("REFUSE_PRE_EXISTING", None))
        v = decide(pre=[pkg()], installed=[pkg()])
        self.assertIsNone(v["remove"])

    def test_a_wrong_publisher_is_ambiguous_and_not_removable(self):
        v = decide(installed=[pkg(Publisher="CN=Somebody Else")])
        self.assertEqual((v["verdict"], v["remove"]), ("AMBIGUOUS", None))

    def test_a_wrong_version_architecture_name_or_resource_is_ambiguous(self):
        for over in ({"Version": "9.9.9.9"}, {"Architecture": "Arm64"}, {"Name": "ATM.McpPrototypeX"}, {"ResourceId": "de-de"},
                     {"PackageFullName": "ATM.McpPrototype_0.2.0.0_x64__short"}, {"PackageFullName": "Other_0.2.0.0_x64__abcdefghjk123"}):
            v = decide(installed=[pkg(**over)])
            self.assertEqual((v["verdict"], v["remove"]), ("AMBIGUOUS", None), over)

    def test_two_packages_of_the_name_are_ambiguous_even_when_one_is_exact(self):
        v = decide(installed=[pkg(), pkg(PackageFullName="ATM.McpPrototype_0.2.0.0_x64__zzzzzzzzzz123")])
        self.assertEqual((v["verdict"], v["remove"]), ("AMBIGUOUS", None))

    def test_a_partial_install_that_leaves_a_package_is_ambiguous_not_owned(self):
        v = decide(ok=False, installed=[pkg()])
        self.assertEqual((v["verdict"], v["remove"]), ("AMBIGUOUS", None), "an exact-looking package after a FAILED install is still not owned")

    def test_a_partial_install_that_leaves_nothing_is_none(self):
        self.assertEqual(decide(ok=False, installed=[])["verdict"], "NONE")
        self.assertEqual(decide(attempted=False, ok=False, installed=[])["verdict"], "NONE")

    def test_a_package_that_appears_without_an_attempt_is_ambiguous(self):
        self.assertEqual(decide(attempted=False, ok=False, installed=[pkg()])["verdict"], "AMBIGUOUS")

    def test_a_succeeded_install_that_shows_no_package_is_ambiguous(self):
        self.assertEqual(decide(installed=[])["verdict"], "AMBIGUOUS")

    def test_the_json_shapes_that_powershell_emits_are_handled(self):
        """EGM finding: PowerShell unrolls an empty result to $null, so `@($null)` is sent as `[null]`; one object may arrive without an array."""
        self.assertEqual(decide(pre=[None], attempted=False, ok=False, installed=[])["verdict"], "NONE", "[null] is no pre-existing package")
        self.assertEqual(decide(pre=[None], installed=[pkg()])["verdict"], "OURS")
        self.assertEqual(decide(installed=[None])["verdict"], "AMBIGUOUS", "an install that shows no package")
        self.assertEqual(own.classify({"expected": EXPECTED, "preExisting": None, "attempted": True, "installSucceeded": True, "installed": [pkg()]})["verdict"], "OURS")

    def test_the_expected_identity_is_read_from_the_generated_package(self):
        manifest = (ROOT / ".github" / "msix-prototype" / "AppxManifest.xml").read_text(encoding="utf-8")
        buf = io.BytesIO()
        with zipfile.ZipFile(buf, "w") as z:
            z.writestr("AppxManifest.xml", manifest)
        path = Path(__file__).with_name("_tmp_ownership.msix")
        try:
            path.write_bytes(buf.getvalue())
            got = own.expected_from_package(path)
        finally:
            path.unlink(missing_ok=True)
        self.assertEqual(got, EXPECTED)

    def test_an_incomplete_manifest_is_refused(self):
        with self.assertRaises(ValueError):
            own.expected_from_manifest('<Package xmlns="urn:x"><Identity Name="a" Publisher="b"/></Package>')
        with self.assertRaises(ValueError):
            own.expected_from_manifest('<Package xmlns="urn:x"/>')

    def test_the_command_line_round_trips_json(self):
        import subprocess
        import sys
        req = {"expected": EXPECTED, "preExisting": [], "attempted": True, "installSucceeded": True, "installed": [pkg()]}
        out = subprocess.run([sys.executable, "-I", str(ROOT / ".github" / "msix-prototype" / "ownership.py"), "classify"], input=json.dumps(req), capture_output=True, text=True)
        self.assertEqual(out.returncode, 0, out.stderr)
        self.assertEqual(json.loads(out.stdout)["verdict"], "OURS")


if __name__ == "__main__":
    unittest.main()
