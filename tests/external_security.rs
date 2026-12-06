mod common;
use serde_json::json;
#[test]
fn explicit_reports_attach_to_source_and_refresh_without_executing_scanners() {
    let dir = common::copy_fixture("lifecycle");
    let manifest = dir.path().join("Cargo.toml");
    let mut cargo = std::fs::read_to_string(&manifest).unwrap();
    cargo.push_str(
        "\n[package.metadata.laravel-brain]\nsecurity-reports = ['.brain/security.json']\n",
    );
    std::fs::write(&manifest, cargo).unwrap();
    std::fs::create_dir_all(dir.path().join(".brain")).unwrap();
    let code = std::fs::read_to_string(dir.path().join("src/lib.rs")).unwrap();
    let line = code
        .lines()
        .position(|l| l.contains("pub async fn load()"))
        .unwrap()
        + 1;
    let file = dir.path().join(".brain/security.json");
    std::fs::write(&file,json!({"findings":[{"file":"src/lib.rs","line":line,"ruleId":"DEMO_RULE","severity":"high","message":"Demonstration report finding"}]}).to_string()).unwrap();
    let before = laravel_brain::fingerprint(dir.path()).unwrap();
    let scan = laravel_brain::scan(dir.path()).unwrap();
    let node = common::node(&scan, "fn::crate::services::load");
    assert!(
        node.data["security"]["issues"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["ruleId"] == "DEMO_RULE")
    );
    assert!(
        scan.graph
            .nodes
            .iter()
            .filter(|n| n.kind == "route")
            .any(|n| n.data["security"]["issues"]
                .as_array()
                .unwrap()
                .iter()
                .any(|i| i["ruleId"] == "DEMO_RULE"))
    );
    std::fs::write(&file, "{\"findings\":[]}").unwrap();
    assert_ne!(before, laravel_brain::fingerprint(dir.path()).unwrap());
    std::fs::write(&file, "{}").unwrap();
    assert!(
        laravel_brain::scan(dir.path()).is_err(),
        "invalid report cannot masquerade as a clean scan"
    );
}
#[test]
fn sarif_semgrep_and_dependency_advisories_are_imported_and_paths_confined() {
    let fixture = common::fixture("lifecycle");
    let root = fixture.canonicalize().unwrap();
    let mut graph = laravel_brain::scan(&root).unwrap().graph;
    for report in [
        json!({"runs":[{"results":[{"ruleId":"SARIF_RULE","message":{"text":"example"},"level":"warning","locations":[{"physicalLocation":{"artifactLocation":{"uri":"src/lib.rs"},"region":{"startLine":1}}}]}]}]}),
        json!({"results":[{"path":"../../outside.rs","check_id":"SEMGREP_RULE","start":{"line":1},"extra":{"message":"example","severity":"ERROR"}}]}),
        json!({"vulnerabilities":{"list":[{"package":{"name":"demo","version":"1.0"},"advisory":{"id":"RUSTSEC-DEMO","title":"example"}}]},"warnings":{}}),
    ] {
        assert_eq!(
            laravel_brain::external_security::apply(&root, &mut graph, &report, "fixture").unwrap(),
            1
        );
    }
    assert!(
        graph
            .nodes
            .iter()
            .filter(|n| n.data["externalReport"].is_string())
            .all(|n| !n.data["file"].as_str().unwrap_or("").contains(".."))
    );
    assert!(laravel_brain::external_security::read(&root, "../../Cargo.toml").is_err());
    graph.normalize();
    graph.validate().unwrap();
}

#[test]
fn failed_sarif_execution_preserves_the_previous_snapshot() {
    let dir = common::copy_fixture("lifecycle");
    let manifest = dir.path().join("Cargo.toml");
    let mut cargo = std::fs::read_to_string(&manifest).unwrap();
    cargo.push_str("\n[package.metadata.laravel-brain]\nsecurity-reports = ['security.json']\n");
    std::fs::write(&manifest, cargo).unwrap();
    let report = dir.path().join("security.json");
    std::fs::write(
        &report,
        json!({"runs":[{"results":[],"invocations":[{"executionSuccessful":true}]}]}).to_string(),
    )
    .unwrap();
    let snapshot = dir.path().join(".brain/snapshot.json");
    laravel_brain::store::rescan(dir.path(), &snapshot).unwrap();
    let previous = std::fs::read(&snapshot).unwrap();
    for invocation in [
        json!({"executionSuccessful":false}),
        json!({"executionSuccessful":true,"toolExecutionNotifications":[{"level":"error","message":{"text":"analysis failed"}}]}),
    ] {
        std::fs::write(
            &report,
            json!({"runs":[{"results":[],"invocations":[invocation]}]}).to_string(),
        )
        .unwrap();
        assert!(
            laravel_brain::store::rescan(dir.path(), &snapshot).is_err(),
            "failed SARIF scan cannot look clean"
        );
        assert_eq!(std::fs::read(&snapshot).unwrap(), previous);
    }
}
