#!/usr/bin/env python3
"""R31-04: who owns an installed MSIX package? One decision function, tested on its own (tests/test_msix_ownership_contract.py).

The hosted prototype installs a throw-away signed package and must remove EXACTLY that package afterwards. Ownership is never inferred from a
late match of name and publisher. It is derived like this:

  1. `expected` reads the identity (Name, Publisher, Version, ProcessorArchitecture) from the GENERATED package, before installation.
  2. The state BEFORE the install is recorded. A package of that name that already exists is refused: it is not ours, and it is never removed.
  3. After the install, `classify` accepts ONE installed package, and only when every identity field equals the expected one and its
     full name has the shape `<Name>_<Version>_<arch>__<13-character publisher id>`. Then, and only then, the verdict is OURS and the
     exact full name is returned for removal.
  4. Everything else is AMBIGUOUS or refused. An ambiguous package is NOT removed: the material stays on the disposable runner, the
     cleanup gate fails and says so. A partial install that leaves a package behind is ambiguous, not owned.

Standard library only. Usage:
  python -I ownership.py expected <package.msix>      -> JSON {Name, Publisher, Version, Architecture}
  python -I ownership.py classify                     -> reads a JSON request on stdin, prints a JSON verdict
"""
import json
import re
import sys
import xml.etree.ElementTree as ET
import zipfile

PUBLISHER_ID = r"[0-9a-z]{13}"


def expected_from_manifest(xml_text):
    root = ET.fromstring(xml_text)
    identity = next((e for e in root.iter() if e.tag.split("}")[-1] == "Identity"), None)
    if identity is None:
        raise ValueError("the package manifest has no Identity element")
    got = {
        "Name": identity.get("Name"),
        "Publisher": identity.get("Publisher"),
        "Version": identity.get("Version"),
        "Architecture": (identity.get("ProcessorArchitecture") or "").lower(),
    }
    if not all(got.values()):
        raise ValueError("the package identity is incomplete")
    return got


def expected_from_package(path):
    with zipfile.ZipFile(path) as z:
        return expected_from_manifest(z.read("AppxManifest.xml").decode("utf-8-sig"))


def exact(package, expected):
    """True only when EVERY identity field of the installed package equals the expected one."""
    if not isinstance(package, dict):
        return False
    arch = str(package.get("Architecture", "")).lower()
    resource = str(package.get("ResourceId") or "").lower()
    full = str(package.get("PackageFullName") or "")
    shape = re.compile("^" + re.escape(f"{expected['Name']}_{expected['Version']}_{expected['Architecture']}__") + PUBLISHER_ID + "$")
    return (
        package.get("Name") == expected["Name"]
        and package.get("Publisher") == expected["Publisher"]
        and str(package.get("Version")) == expected["Version"]
        and arch == expected["Architecture"]
        and resource in ("", "neutral")
        and bool(shape.match(full))
    )


def classify(request):
    """request: {expected, preExisting: [pkg], attempted: bool, installSucceeded: bool, installed: [pkg]} -> {verdict, remove, reason}"""
    expected = request["expected"]
    pre = [p for p in (request.get("preExisting") or []) if p]  # PowerShell sends [null] for an empty result
    installed = [p for p in (request.get("installed") or []) if p]
    if pre:
        return {"verdict": "REFUSE_PRE_EXISTING", "remove": None, "reason": "a package of this name existed before the install; it is not ours"}
    if not request.get("attempted"):
        if installed:
            return {"verdict": "AMBIGUOUS", "remove": None, "reason": "no install was attempted, yet a package of this name is present"}
        return {"verdict": "NONE", "remove": None, "reason": "nothing was installed"}
    if not request.get("installSucceeded"):
        if installed:
            return {"verdict": "AMBIGUOUS", "remove": None, "reason": "the install did not complete and a package of this name is present"}
        return {"verdict": "NONE", "remove": None, "reason": "the install did not complete and nothing is installed"}
    if len(installed) != 1:
        return {"verdict": "AMBIGUOUS", "remove": None, "reason": f"expected exactly one installed package, found {len(installed)}"}
    if not exact(installed[0], expected):
        return {"verdict": "AMBIGUOUS", "remove": None, "reason": "the installed package does not have the expected identity"}
    return {"verdict": "OURS", "remove": installed[0]["PackageFullName"], "reason": "exact identity"}


def main(argv):
    if len(argv) >= 3 and argv[1] == "expected":
        print(json.dumps(expected_from_package(argv[2])))
        return 0
    if len(argv) == 2 and argv[1] == "classify":
        print(json.dumps(classify(json.loads(sys.stdin.read()))))
        return 0
    print(__doc__, file=sys.stderr)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv))
