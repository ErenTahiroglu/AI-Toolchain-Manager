"""T8 isolation (round 3): the confirmation policy engine must not expand authority, claim native confirmation, or bypass real-operation gates.

Source-backed checks (the desktop crate is built only on the hosted runners). They pin the properties that matter:
the gate facts are named and not attested; the flow never creates a D0 grant or changes a mode; the policy is consulted before the real-operation
closure and the closure stays; the engine file lists the deferred hazards honestly.
"""
import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SRC = ROOT / "src-tauri" / "src"


def text(p):
    return Path(p).read_text(encoding="utf-8").replace("\r\n", "\n")


FLOW = text(SRC / "install_flow.rs")
ENGINE = text(SRC / "confirmation_policy.rs")
DOC = text(ROOT / "docs" / "mcp60" / "T8_ISOLATION_AND_DEFERRED.md")


def production(src):
    return src.split("#[cfg(test)]\n#[path")[0] if "#[cfg(test)]\n#[path" in src else src


class GateClassification(unittest.TestCase):
    def test_the_gate_facts_are_named_constants_stated_once(self):
        self.assertEqual(len(re.findall(r"^const GATE_PER_OPERATION_ACKNOWLEDGED: bool = true;$", FLOW, re.M)), 1)
        self.assertEqual(len(re.findall(r"^const GATE_REAL_OPERATION: bool = false;$", FLOW, re.M)), 1)
        gate = FLOW[FLOW.index("fn policy_gate("):FLOW.index("pub(crate) fn set_policy_for_test")]
        self.assertIn("real_operation: GATE_REAL_OPERATION", gate)
        self.assertIn("per_operation_native: GATE_PER_OPERATION_ACKNOWLEDGED", gate)
        self.assertNotRegex(gate, r"per_operation_native:\s*true")
        self.assertNotRegex(gate, r"real_operation:\s*false")

    def test_the_gate_does_not_claim_native_confirmation(self):
        doc = FLOW[FLOW.index("/// T8: the policy decides before anything else"):FLOW.index("fn policy_gate(")]
        self.assertIn("NOT a native OS confirmation", doc)
        self.assertNotIn("This call IS the per-operation native confirmation", FLOW)
        self.assertNotIn("one native confirmation, with an explicit acknowledgement", FLOW)

    def test_the_flow_never_creates_a_grant_or_changes_a_mode_or_the_policy_record(self):
        prod = production(FLOW)
        for needle in ("confirmation_policy::grant", "set_mode(", "revoke_grant(", "revoke_policy(", "D0Acknowledgement", "Mode::D0", "Mode::D2"):
            self.assertNotIn(needle, prod, needle)
        self.assertEqual(prod.count("onboard("), 1, "the only start is the in-memory D1 default")
        self.assertIn("Mode::D1Standard", prod)

    def test_the_policy_is_consulted_exactly_once_and_before_any_real_operation_path(self):
        prod = production(FLOW)
        self.assertEqual(prod.count("self.policy_gate("), 1)
        self.assertIn('Err("production_adapter_not_enabled")', prod, "the real-operation closure still exists")
        self.assertIn('Mode::Production => Err(TxnError::Refused("production_adapter_not_enabled"))', text(SRC / "adapter.rs"))

    def test_no_other_production_file_uses_the_policy_engine(self):
        for p in SRC.glob("*.rs"):
            if p.name in ("install_flow.rs", "confirmation_policy.rs", "confirmation_policy_tests.rs", "install_flow_tests.rs", "lib.rs", "mcp_status.rs"):
                continue
            self.assertNotIn("confirmation_policy", text(p), p.name)

    def test_the_engine_still_refuses_a_real_operation_before_reading_the_policy(self):
        decide = ENGINE[ENGINE.index("pub fn decide("):ENGINE.index("pub fn serialize(")]
        self.assertIn("if req.real_operation {", decide)
        self.assertLess(decide.index("if req.real_operation {"), decide.index("match rec {"), "the real-operation refusal comes first")


class DeferredList(unittest.TestCase):
    ITEMS = (
        "checked epoch and generation arithmetic", "grant replacement", "persistent rollback protection", "checked timestamp arithmetic",
        "clock rollback within an interval", "durable atomic grant consumption", "native confirmation provenance",
        "immutable operation and artifact binding", "audit of assurance and result", "onboarding, persistence and D0/D1/D2 flows",
    )

    def test_every_deferred_item_is_recorded_in_the_doc(self):
        low = DOC.lower()
        for item in self.ITEMS:
            self.assertIn(item.lower(), low, item)

    def test_the_provisional_limits_are_named_as_author_choices(self):
        self.assertIn("provisional", DOC.lower())
        for v in ("8 h", "5 operations", "8 catalog ids"):
            self.assertIn(v, DOC)

    def test_the_saturating_sites_the_doc_names_still_exist(self):
        self.assertGreaterEqual(ENGINE.count("saturating_"), 3, "the deferred arithmetic hazard is real and recorded, not silently fixed here")


if __name__ == "__main__":
    unittest.main()
