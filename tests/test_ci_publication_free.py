"""R2-05: source-backed event-condition tests for the publication policy of the workflows.

Standard library only (the runners have no PyYAML). The workflow files are read as text. A small evaluator runs the `if:` conditions of
every job and step for each event that is relevant to the proposed #60 integration. A "publishing step" is one that uploads an artifact,
creates a release, deploys, or builds the experimental jq-pilot executable. The policy:

  * a pull request (draft or not), a push to development, a push to main and a push to a review branch run NO publishing step in
    `ci.yml` and `mcp-mvp-review.yml`;
  * in `ci.yml` the uploads exist only behind a manual dispatch whose input `publish_artifacts` is true (default false);
  * the experimental jq-pilot executable is not built by `ci.yml` at all;
  * the only other tracked workflow with an upload (`atm-gov-02-ci-pilot.yml`) runs only by a manual dispatch, and uploads only when the input
    `publish_assessment_artifact` is true (default false). A commit message authorizes nothing (round 3.1, C1).
  * the scan covers the TRACKED workflow files only (`git ls-files`): the integration surface is the committed tree. A workflow file that is
    present in the working folder but untracked (the owner's local jq workflow) is NOT part of that surface. It is reported separately as a
    local workspace hazard and is never called publication-free.

Run `python tests/test_ci_publication_free.py --matrix` to print the side-effect matrix.
"""
import re
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
WORKFLOWS = ROOT / ".github" / "workflows"

PUBLISH_USES = ("actions/upload-artifact", "softprops/action-gh-release", "actions/deploy-pages", "actions/attest", "actions/upload-pages-artifact",
               "actions/create-release", "ncipollo/release-action", "peaceiris/actions-gh-pages", "actions/cache/save")
PUBLISH_RUN = (re.compile(r"\bgh\s+release\b"), re.compile(r"\b(npm|cargo)\s+publish\b"), re.compile(r"\bdocker\s+push\b"), re.compile(r"tauri\s+build[^\n]*--features[ =]jq-pilot"), re.compile(r"\bgh\s+api\b[^\n]*releases"), re.compile(r"tauri\s+build[^\n]*--features\s+jq-pilot"))

SCENARIOS = {
    "pull_request -> development (also a draft PR)": {"event_name": "pull_request", "ref": "refs/pull/1/merge", "base": "development", "message": ""},
    "push -> development": {"event_name": "push", "ref": "refs/heads/development", "base": "", "message": "Merge pull request"},
    "pull_request -> main": {"event_name": "pull_request", "ref": "refs/pull/2/merge", "base": "main", "message": ""},
    "push -> main": {"event_name": "push", "ref": "refs/heads/main", "base": "", "message": "Merge pull request"},
    "push -> review/mcp60-s1-windows-v3": {"event_name": "push", "ref": "refs/heads/review/mcp60-s1-windows-v3", "base": "", "message": "docs"},
    "push -> development with the old marker [pilot-opt-in] in the message": {
        "event_name": "push", "ref": "refs/heads/development", "base": "", "message": "x [pilot-opt-in]"},
    "workflow_dispatch, publish_artifacts=false (default)": {"event_name": "workflow_dispatch", "ref": "refs/heads/development", "base": "", "message": "", "publish": False},
    "workflow_dispatch, publish_artifacts=true (manual)": {"event_name": "workflow_dispatch", "ref": "refs/heads/development", "base": "", "message": "", "publish": True},
}


# ---------------------------------------------------------------------------------------------------------------------
# A small evaluator for the `if:` grammar these workflows use
# ---------------------------------------------------------------------------------------------------------------------
TOKEN = re.compile(r"\s*(?:(?P<str>'[^']*')|(?P<op>==|!=|&&|\|\||[()!,])|(?P<id>[A-Za-z_][\w.\-]*))")


def tokens(text):
    pos, out = 0, []
    text = text.strip()
    while pos < len(text):
        m = TOKEN.match(text, pos)
        if not m or m.end() == pos:
            raise ValueError(f"cannot read condition near {text[pos:pos + 20]!r}")
        pos = m.end()
        out.append(m.group("str") or m.group("op") or m.group("id"))
    return out


def evaluate(expr, ctx):
    expr = expr.strip()
    if expr.startswith("${{") and expr.endswith("}}"):
        expr = expr[3:-2]
    toks = tokens(expr)
    i = 0

    def peek():
        return toks[i] if i < len(toks) else None

    def take():
        nonlocal i
        i += 1
        return toks[i - 1]

    def value(name):
        if name in ("true", "false"):
            return name == "true"
        return ctx.get(name, "")

    def primary():
        t = take()
        if t == "(":
            v = or_()
            assert take() == ")"
            return v
        if t == "!":
            return not primary()
        if t.startswith("'"):
            return t[1:-1]
        if peek() == "(":  # a function call
            take()
            args = []
            while peek() != ")":
                args.append(or_())
                if peek() == ",":
                    take()
            take()
            if t == "always":
                return True
            if t == "contains":
                return str(args[1]) in str(args[0])
            raise ValueError(f"unknown function {t}")
        return value(t)

    def eq():
        left = primary()
        while peek() in ("==", "!="):
            op = take()
            right = primary()
            if isinstance(left, bool) != isinstance(right, bool) and isinstance(left if not isinstance(left, bool) else right, str) and (left if not isinstance(left, bool) else right) != "":
                # real Actions compares a boolean with a string as numbers ('true' is NaN): this evaluator refuses to guess
                raise ValueError("comparison of a boolean with a non-empty string is not modelled")
            if isinstance(left, bool) or isinstance(right, bool):
                same = bool(left) == bool(right)
            else:
                same = left == right
            left = same if op == "==" else not same
        return left

    def and_():
        left = eq()
        while peek() == "&&":
            take()
            right = eq()
            left = bool(left) and bool(right)
        return left

    def or_():
        left = and_()
        while peek() == "||":
            take()
            right = and_()
            left = bool(left) or bool(right)
        return left

    result = or_()
    assert i == len(toks), f"unread tokens in {expr!r}"
    return bool(result)


# ---------------------------------------------------------------------------------------------------------------------
# A line-based reader for the parts of a workflow that matter here
# ---------------------------------------------------------------------------------------------------------------------
def tracked_workflows():
    """Names of the workflow files that git tracks (the committed integration surface)."""
    import subprocess
    out = subprocess.run(["git", "ls-files", "--", ".github/workflows"], cwd=ROOT, capture_output=True, text=True, check=True).stdout
    return sorted(Path(l).name for l in out.splitlines() if l.endswith((".yml", ".yaml")))


def untracked_workflows():
    """Workflow files in the working folder that git does not track: a local workspace hazard, not part of the integration tree."""
    return sorted(p.name for p in WORKFLOWS.glob("*.y*ml") if p.name not in tracked_workflows())


def read(name):
    assert name in tracked_workflows(), f"{name} is not a tracked workflow"
    return (WORKFLOWS / name).read_text(encoding="utf-8").replace("\r\n", "\n")


def triggers(text):
    """{event: [branches] or None}, from the top-level `on:` block."""
    lines = text.split("\n")
    start = next(i for i, l in enumerate(lines) if l.startswith("on:"))
    out, current = {}, None
    for l in lines[start + 1:]:
        if l and not l.startswith(" "):
            break
        m = re.match(r"^  ([a-z_]+):\s*$", l)
        if m:
            current = m.group(1)
            out[current] = None
            continue
        b = re.match(r"^    branches:\s*\[(.*)\]\s*$", l)
        if b and current:
            out[current] = [x.strip() for x in b.group(1).split(",")]
    return out


def jobs(text):
    """[(job id, job-level if, [step dicts])]. A step is {name, uses, if, run}."""
    lines = text.split("\n")
    start = next(i for i, l in enumerate(lines) if l.startswith("jobs:"))
    result, job, steps, step, in_steps = [], None, [], None, False
    for l in lines[start + 1:]:
        m = re.match(r"^  ([A-Za-z0-9_\-]+):\s*$", l)
        if m:
            if job:
                result.append((job["id"], job["if"], steps))
            job, steps, step, in_steps = {"id": m.group(1), "if": None}, [], None, False
            continue
        if job is None:
            continue
        jm = re.match(r"^    if:\s*(.+)$", l)
        if jm and not in_steps:
            job["if"] = jm.group(1).strip()
        if re.match(r"^    steps:\s*$", l):
            in_steps = True
            continue
        if not in_steps:
            continue
        sm = re.match(r"^      - (.*)$", l)
        if sm:
            step = {"name": "", "uses": "", "if": None, "run": ""}
            steps.append(step)
            first = sm.group(1)
            l = "        " + first
        if step is None:
            continue
        for key in ("name", "uses", "if"):
            km = re.match(rf"^        {key}:\s*(.+)$", l)
            if km:
                step[key] = km.group(1).strip()
        if l.startswith("          ") or re.match(r"^        run:", l):
            step["run"] += l + "\n"
    if job:
        result.append((job["id"], job["if"], steps))
    return result


def context(scenario, matrix_name=None):
    ctx = {
        "github.event_name": scenario["event_name"],
        "github.ref": scenario["ref"],
        "github.event.head_commit.message": scenario["message"],
        "runner.environment": "github-hosted",
        "inputs.publish_artifacts": bool(scenario.get("publish", False)),
        "inputs.publish_assessment_artifact": bool(scenario.get("publish", False)),
    }
    if matrix_name:
        ctx["matrix.name"] = matrix_name
    return ctx


def fires(text, scenario):
    t = triggers(text)
    ev = scenario["event_name"]
    if ev not in t:
        return False
    branches = t[ev]
    if branches is None:
        return True
    if ev == "push":
        return scenario["ref"].removeprefix("refs/heads/") in branches
    if ev == "pull_request":
        return scenario["base"] in branches
    return True


def is_publishing(step):
    if any(step["uses"].startswith(u) for u in PUBLISH_USES):
        return True
    return any(p.search(step["run"]) for p in PUBLISH_RUN)


def publishing_steps(name, scenario):
    text = read(name)
    if not fires(text, scenario):
        return None
    out = []
    for job_id, job_if, steps in jobs(text):
        for matrix_name in ("windows-x64", "macos-arm64") if "matrix.name" in text else (None,):
            ctx = context(scenario, matrix_name)
            if job_if is not None and not evaluate(job_if, ctx):
                continue
            for s in steps:
                if is_publishing(s) and (s["if"] is None or evaluate(s["if"], ctx)):
                    out.append(f"{job_id}/{matrix_name or '-'}: {s['uses'] or s['name'] or 'run step'}")
    return out


def matrix_text():
    lines = ["| Event | " + " | ".join(("ci.yml", "mcp-mvp-review.yml", "atm-gov-02-ci-pilot.yml", "license-check.yml")) + " |", "|---|---|---|---|---|"]
    for label, sc in SCENARIOS.items():
        cells = []
        for wf in ("ci.yml", "mcp-mvp-review.yml", "atm-gov-02-ci-pilot.yml", "license-check.yml"):
            r = publishing_steps(wf, sc)
            cells.append("does not run" if r is None else ("no publishing step" if not r else f"PUBLISHES: {len(r)} step(s)"))
        lines.append(f"| {label} | " + " | ".join(cells) + " |")
    hazards = untracked_workflows()
    if hazards:
        lines.append("")
        lines.append("LOCAL WORKSPACE HAZARD (untracked, NOT in the committed tree, NOT scanned, NOT claimed publication-free): " + ", ".join(hazards))
    return "\n".join(lines)


class EvaluatorTests(unittest.TestCase):
    def test_the_condition_grammar(self):
        ctx = {"github.event_name": "push", "github.ref": "refs/heads/development", "matrix.name": "windows-x64", "inputs.publish_artifacts": False}
        self.assertTrue(evaluate("matrix.name == 'windows-x64' && github.event_name == 'push'", ctx))
        self.assertFalse(evaluate("inputs.publish_artifacts == true", ctx))
        self.assertTrue(evaluate("always() && !(github.event_name == 'pull_request')", ctx))
        self.assertTrue(evaluate("github.event_name == 'workflow_dispatch' || contains(github.ref, 'development')", ctx))
        self.assertFalse(evaluate("contains(github.event.head_commit.message, '[pilot-opt-in]')", ctx))

    def test_the_parser_finds_the_known_steps(self):
        names = [s["name"] for _, _, steps in jobs(read("ci.yml")) for s in steps]
        self.assertIn("Whole-tree integrity (nothing tracked changed, nothing untracked appeared) [shared stage]", names)
        self.assertEqual(sum(1 for _, _, steps in jobs(read("ci.yml")) for s in steps if s["uses"].startswith("actions/upload-artifact")), 3)


class PublicationPolicyTests(unittest.TestCase):
    def test_no_integration_event_publishes_anything_from_the_permanent_or_review_workflows(self):
        for label, sc in SCENARIOS.items():
            if sc["event_name"] == "workflow_dispatch":
                continue
            for wf in ("ci.yml", "mcp-mvp-review.yml"):
                self.assertEqual(publishing_steps(wf, sc) or [], [], f"{wf} publishes for: {label}")

    def test_uploads_in_ci_exist_only_behind_a_manual_dispatch_that_defaults_to_false(self):
        text = read("ci.yml")
        self.assertRegex(text, r"workflow_dispatch:\n    inputs:\n      publish_artifacts:\n(?:        .*\n)*?        default: false\n")
        self.assertEqual(publishing_steps("ci.yml", SCENARIOS["workflow_dispatch, publish_artifacts=false (default)"]), [])
        manual = publishing_steps("ci.yml", SCENARIOS["workflow_dispatch, publish_artifacts=true (manual)"])
        self.assertEqual(len(manual), 6, manual)  # three uploads on each of the two jobs
        for _, _, steps in jobs(text):
            for s in steps:
                if s["uses"].startswith("actions/upload-artifact"):
                    self.assertIn("github.event_name == 'workflow_dispatch'", s["if"] or "")
                    self.assertIn("inputs.publish_artifacts == true", s["if"] or "")

    def test_the_experimental_jq_pilot_executable_is_not_built_or_uploaded_by_the_permanent_workflow(self):
        text = read("ci.yml")
        self.assertNotIn("atm-jq-pilot-experimental", text)
        self.assertNotIn("jq-pilot-experimental-unsigned", text)
        for line in text.splitlines():
            if "tauri build" in line:
                self.assertNotIn("jq-pilot", line, "no packaged jq-pilot build in ci.yml")
        # the feature is still linted, tested and refused on macOS (the verification work is preserved)
        self.assertIn("--features jq-pilot -- -D warnings", text)
        self.assertIn("jq-pilot feature is refused on macOS", text)

    def test_the_two_required_platform_jobs_keep_their_names_and_the_hash_step_stays_local(self):
        text = read("ci.yml")
        self.assertIn("name: ${{ matrix.name }}", text)
        self.assertIn("- name: windows-x64", text)
        self.assertIn("- name: macos-arm64", text)
        self.assertIn("Record the SHA-256 of the unsigned device-test binary", text)
        self.assertIn("SHA256.txt", text)

    def test_pull_requests_never_start_the_marker_workflow_and_a_push_needs_the_explicit_marker(self):
        gov = read("atm-gov-02-ci-pilot.yml")
        for label, sc in SCENARIOS.items():
            if sc["event_name"] == "pull_request" or (sc["event_name"] == "push" and "marker" not in label):
                self.assertFalse(publishing_steps("atm-gov-02-ci-pilot.yml", sc), f"{label}")
        marked = publishing_steps("atm-gov-02-ci-pilot.yml", SCENARIOS["push -> development with the old marker [pilot-opt-in] in the message"])
        self.assertIsNone(marked, "a commit message no longer starts the workflow at all (C1)")
        self.assertNotIn("pilot-opt-in", "".join(l for l in gov.splitlines() if not l.lstrip().startswith("#")))
        self.assertEqual(publishing_steps("atm-gov-02-ci-pilot.yml", SCENARIOS["workflow_dispatch, publish_artifacts=false (default)"]), [])
        self.assertEqual(len(publishing_steps("atm-gov-02-ci-pilot.yml", SCENARIOS["workflow_dispatch, publish_artifacts=true (manual)"])), 1)
        self.assertEqual(triggers(gov).keys(), {"workflow_dispatch"}, "no push and no pull_request trigger")

    def test_no_workflow_has_a_release_deploy_or_attest_step_or_a_write_token(self):
        for name in tracked_workflows():
            text = read(name)
            path = Path(name)
            for bad in ("gh release", "action-gh-release", "deploy-pages", "actions/attest", "id-token: write", "contents: write", "packages: write", "write-all", "actions: write", "pull-requests: write"):
                self.assertNotIn(bad, text, f"{path.name}: {bad}")


class CommittedTreeTests(unittest.TestCase):
    def test_the_scan_covers_exactly_the_tracked_workflows(self):
        self.assertEqual(tracked_workflows(), ["atm-gov-02-ci-pilot.yml", "ci.yml", "license-check.yml", "mcp-mvp-review.yml"])

    def test_the_owner_jq_workflow_is_not_tracked_and_is_reported_as_a_local_hazard_when_present(self):
        import subprocess
        name = "jq-pilot-exact-source-build.yml"
        self.assertNotIn(name, tracked_workflows())
        head = subprocess.run(["git", "ls-tree", "-r", "--name-only", "HEAD", "--", ".github/workflows"], cwd=ROOT, capture_output=True, text=True).stdout
        self.assertNotIn(name, head, "absent from the candidate commit tree")
        index = subprocess.run(["git", "ls-files", "--stage", "--", ".github/workflows"], cwd=ROOT, capture_output=True, text=True).stdout
        self.assertNotIn(name, index, "absent from the index")
        if (WORKFLOWS / name).exists():
            self.assertIn(name, untracked_workflows())
            self.assertIn("LOCAL WORKSPACE HAZARD", matrix_text())

    def test_there_is_no_local_action_and_no_reusable_workflow_in_the_tracked_tree(self):
        self.assertFalse((ROOT / ".github" / "actions").exists())
        for name in tracked_workflows():
            for line in read(name).splitlines():
                code = line.split("#")[0]
                self.assertNotRegex(code, r"uses:\s*\./", f"{name}: a local action or reusable workflow")

    def test_the_cache_side_effects_are_exactly_the_known_set_and_are_not_publication(self):
        """A cache save is a remote side effect that is NOT artifact publication. It is pinned, not broadened (round 3.1, C7)."""
        found = {}
        for name in tracked_workflows():
            n = sum(1 for l in read(name).splitlines() if l.strip().startswith(("- uses: actions/cache@", "uses: actions/cache@")))
            if n:
                found[name] = n
        self.assertEqual(found, {"atm-gov-02-ci-pilot.yml": 1, "ci.yml": 1})
        ci = read("ci.yml")
        self.assertIn("key: cargo-${{ matrix.name }}-${{ hashFiles('src-tauri/Cargo.lock') }}", ci)
        self.assertEqual(read("mcp-mvp-review.yml").count("actions/cache"), 0, "the review workflow has no cache at all")


if __name__ == "__main__":
    if "--matrix" in sys.argv:
        print(matrix_text())
    else:
        unittest.main()
