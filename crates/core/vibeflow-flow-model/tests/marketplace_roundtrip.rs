//! Lossless round trip and validation of the local marketplace templates (CA-VF-6 static part,
//! phase 2 acceptance « aller-retour flowData identique »).

use serde_json::Value;
use std::path::PathBuf;
use vibeflow_flow_model::{FlowData, validation};

fn templates() -> Vec<(String, String)> {
    let dir =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../assets/marketplaces/agentflowsv2");
    let mut out = Vec::new();
    for e in std::fs::read_dir(&dir).expect("assets/marketplaces/agentflowsv2") {
        let p = e.unwrap().path();
        if p.extension().and_then(|x| x.to_str()) == Some("json") {
            out.push((
                p.file_name().unwrap().to_string_lossy().into_owned(),
                std::fs::read_to_string(&p).unwrap(),
            ));
        }
    }
    assert_eq!(out.len(), 14, "14 agentflow templates expected");
    out
}

#[test]
fn templates_roundtrip_without_loss() {
    for (name, text) in templates() {
        let original: Value = serde_json::from_str(&text).unwrap();
        let flow: FlowData =
            serde_json::from_value(original.clone()).unwrap_or_else(|e| panic!("{name}: {e}"));
        let back: Value = serde_json::to_value(&flow).unwrap();
        assert_eq!(original, back, "round trip changed {name}");
    }
}

#[test]
fn templates_have_one_start_and_consistent_edges() {
    for (name, text) in templates() {
        let flow = FlowData::parse(&text).unwrap();
        let starts = flow
            .nodes
            .iter()
            .filter(|n| n.data.name == "startAgentflow")
            .count();
        assert_eq!(starts, 1, "{name}");
        let issues = validation::validate_flow(&flow, None);
        assert!(
            !issues.iter().any(|r| r.name == "edge"),
            "{name}: {issues:?}"
        );
    }
}
