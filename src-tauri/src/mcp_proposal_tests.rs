//! MVP C (#61) bridge: the desktop recomputes exactly the digest that `atm-mcp` `atm_install_proposal_v1` returns. Both crates assert the
//! same vectors (`atm-mcp/tests/fixtures/proposal/VECTORS.json`), so neither side can drift alone.

use crate::{approval::Action, mcp_proposal as mp};
use serde_json::Value;

const VECTORS: &str = include_str!("../../atm-mcp/tests/fixtures/proposal/VECTORS.json");

#[test]
fn the_desktop_digest_equals_the_shared_mcp_vectors() {
    let v: Value = serde_json::from_str(VECTORS).unwrap();
    assert_eq!(mp::catalog_data_sha256(), v["catalogDataSha256"].as_str().unwrap(), "catalog data changed: regenerate VECTORS.json");
    let vectors = v["vectors"].as_array().unwrap();
    assert_eq!(vectors.len(), 4);
    for x in vectors {
        let s = |k: &str| x[k].as_str().unwrap().to_string();
        assert_eq!(
            mp::proposal_digest(&s("catalogId"), &s("kind"), &mp::catalog_data_sha256(), &s("platform"), &s("operation")),
            s("proposalDigest")
        );
    }
}

#[test]
fn the_check_is_closed() {
    let data = mp::catalog_data_sha256();
    let good = mp::proposal_digest("graphify", "executable_tool", &data, mp::MCP_TARGET_MSVC, "INSTALL");
    assert_eq!(mp::check(&good, "graphify", "executable_tool", "windows-x64", Action::Install), Ok(()));
    assert_eq!(mp::check(&good, "graphify", "executable_tool", "macos-arm64", Action::Install), Err(mp::Mismatch::DifferentProposal));
    assert_eq!(mp::check(&good, "graphify", "executable_tool", "windows-x64", Action::Uninstall), Err(mp::Mismatch::DifferentProposal));
    assert_eq!(mp::check(&good, "gitleaks", "executable_tool", "windows-x64", Action::Install), Err(mp::Mismatch::DifferentProposal));
    assert_eq!(mp::check(&good, "graphify", "executable_tool", "windows-x64", Action::Update), Err(mp::Mismatch::UnsupportedOperation));
    assert_eq!(mp::check(&good.to_uppercase(), "graphify", "executable_tool", "windows-x64", Action::Install), Err(mp::Mismatch::BadShape));
    assert_eq!(mp::check(&good[..63], "graphify", "executable_tool", "windows-x64", Action::Install), Err(mp::Mismatch::BadShape));
    assert_eq!(mp::mcp_platform("windows-x64"), mp::MCP_TARGET_MSVC);
    assert_eq!(mp::mcp_platform("macos-arm64"), "other");
    // ids that no MCP server can propose: a pilot entry and a user entry are refused even with a self-computed digest
    for id in ["jq", "my-own-tool"] {
        let d = mp::proposal_digest(id, "executable_tool", &data, mp::MCP_TARGET_MSVC, "INSTALL");
        assert_eq!(mp::check(&d, id, "executable_tool", "windows-x64", Action::Install), Err(mp::Mismatch::NotProposable), "{id}");
    }
    // a database kind that differs from the embedded data is refused
    let d = mp::proposal_digest("graphify", "skill", &data, mp::MCP_TARGET_MSVC, "INSTALL");
    assert_eq!(mp::check(&d, "graphify", "skill", "windows-x64", Action::Install), Err(mp::Mismatch::DifferentProposal));
    assert_eq!(crate::catalog::embedded_kind("graphify"), Some("executable_tool"));
    assert_eq!(crate::catalog::embedded_kind("jq"), None);
    for m in [mp::Mismatch::BadShape, mp::Mismatch::NotProposable, mp::Mismatch::UnsupportedOperation, mp::Mismatch::DifferentProposal] {
        assert!(m.code().starts_with("mcp_proposal_"));
    }
}
