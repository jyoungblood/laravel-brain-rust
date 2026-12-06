//! Rust translations of the pinned upstream IncrementalAnalyzerTest / IncrementalMergeTest.
use laravel_brain::{graph::Scan, store};
use std::{fs, path::Path};
fn fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("src")).unwrap();
    fs::write(
        dir.path().join("Cargo.toml"),
        r#"[package]
name = "incremental-fixture"
version = "0.1.0"
edition = "2024"

[dependencies]
laravel-rust = "=0.2.0"
axum = "0.8"
"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("src/lib.rs"),
        r#"mod a;
mod b;
mod service;
use laravel::routing::Router;

pub fn routes(r: &mut Router) {
    r.get("/a", a::index);
    r.get("/b", b::index);
}
"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("src/a.rs"),
        "pub fn index() { crate::service::run(); }",
    )
    .unwrap();
    fs::write(
        dir.path().join("src/b.rs"),
        "pub fn index() { crate::service::run(); }",
    )
    .unwrap();
    fs::write(
        dir.path().join("src/service.rs"),
        "pub fn run() {} pub fn extra() {}",
    )
    .unwrap();
    dir
}
fn equivalent(actual: &Scan, root: &Path) {
    let clean = laravel_brain::scan(root).unwrap();
    assert_eq!(actual.graph.nodes, clean.graph.nodes);
    assert_eq!(actual.graph.edges, clean.graph.edges);
    assert_eq!(actual.diagnostics, clean.diagnostics);
    assert_eq!(actual.sources, clean.sources);
    assert_eq!(
        actual.tabs.keys().collect::<Vec<_>>(),
        clean.tabs.keys().collect::<Vec<_>>()
    );
    for (id, tab) in &actual.tabs {
        assert_eq!(tab.nodes, clean.tabs[id].nodes, "{id}");
        assert_eq!(tab.edges, clean.tabs[id].edges, "{id}");
    }
}
#[test]
fn body_edit_reuses_unchanged_functions_and_matches_a_clean_rebuild() {
    let dir = fixture();
    let store = dir.path().join(".brain/snapshot.json");
    let first = store::rescan(dir.path(), &store).unwrap();
    assert_eq!(first.manifest["analysis"]["mode"], "full");
    fs::write(
        dir.path().join("src/a.rs"),
        "pub fn index() { let answer=41+1; crate::service::run(); }",
    )
    .unwrap();
    let edited = store::rescan(dir.path(), &store).unwrap();
    assert_eq!(edited.manifest["analysis"]["mode"], "incremental");
    assert!(
        edited.manifest["analysis"]["reusedFunctions"]
            .as_u64()
            .unwrap()
            > 0
    );
    assert!(
        edited.manifest["analysis"]["analyzedFunctions"]
            .as_u64()
            .unwrap()
            > 0
    );
    equivalent(&edited, dir.path());
}

#[test]
fn unchanged_input_skips_analysis_and_engine_mismatch_rebuilds() {
    let dir = fixture();
    let path = dir.path().join(".brain/snapshot.json");
    store::rescan(dir.path(), &path).unwrap();
    let unchanged = store::rescan(dir.path(), &path).unwrap();
    assert_eq!(unchanged.manifest["analysis"]["mode"], "unchanged");
    assert_eq!(unchanged.manifest["analysis"]["analyzedFunctions"], 0);
    equivalent(&unchanged, dir.path());
    let mut stale = unchanged;
    stale.analysis_cache.as_mut().unwrap().engine = "old scanner".into();
    store::save(&path, &mut stale).unwrap();
    let rebuilt = store::rescan(dir.path(), &path).unwrap();
    assert_eq!(rebuilt.manifest["analysis"]["mode"], "full");
    equivalent(&rebuilt, dir.path());
}

#[test]
fn changed_call_target_with_same_edge_count_falls_back_without_stale_edges() {
    let dir = fixture();
    let path = dir.path().join(".brain/snapshot.json");
    let old = store::rescan(dir.path(), &path).unwrap();
    fs::write(
        dir.path().join("src/a.rs"),
        "pub fn index() { crate::service::extra(); }",
    )
    .unwrap();
    let new = store::rescan(dir.path(), &path).unwrap();
    assert_eq!(new.manifest["analysis"]["mode"], "full");
    assert_eq!(new.graph.edges.len(), old.graph.edges.len());
    assert!(
        new.graph
            .edges
            .iter()
            .any(|e| e.source == "fn::crate::a::index" && e.target == "fn::crate::service::extra")
    );
    assert!(
        !new.graph
            .edges
            .iter()
            .any(|e| e.source == "fn::crate::a::index" && e.target == "fn::crate::service::run")
    );
    equivalent(&new, dir.path());
}

#[test]
fn additions_deletions_route_import_and_configuration_edits_match_clean_scans() {
    let dir = fixture();
    let path = dir.path().join(".brain/snapshot.json");
    store::rescan(dir.path(), &path).unwrap();
    // BuildFingerprintTest: even unreferenced added/deleted source invalidates a narrow scope.
    let new_file = dir.path().join("src/new.rs");
    fs::write(&new_file, "pub fn fresh() {}").unwrap();
    let added = store::rescan(dir.path(), &path).unwrap();
    assert_eq!(added.manifest["analysis"]["mode"], "full");
    equivalent(&added, dir.path());
    fs::remove_file(new_file).unwrap();
    let deleted = store::rescan(dir.path(), &path).unwrap();
    assert_eq!(deleted.manifest["analysis"]["mode"], "full");
    equivalent(&deleted, dir.path());
    let root = dir.path().join("src/lib.rs");
    let text = fs::read_to_string(&root).unwrap();
    fs::write(&root, text.replace("/a", "/changed")).unwrap();
    let route = store::rescan(dir.path(), &path).unwrap();
    assert_eq!(route.manifest["analysis"]["mode"], "full");
    equivalent(&route, dir.path());
    fs::write(
        dir.path().join("src/a.rs"),
        "use crate::service::extra as run; pub fn index() { run(); }",
    )
    .unwrap();
    let imported = store::rescan(dir.path(), &path).unwrap();
    assert_eq!(imported.manifest["analysis"]["mode"], "full");
    equivalent(&imported, dir.path());
    let cargo = dir.path().join("Cargo.toml");
    let text = fs::read_to_string(&cargo).unwrap();
    fs::write(
        cargo,
        format!(
            "{text}\n[package.metadata.laravel-brain.security]\ntrusted-write-uris=['/changed']\n"
        ),
    )
    .unwrap();
    let configured = store::rescan(dir.path(), &path).unwrap();
    assert_eq!(configured.manifest["analysis"]["mode"], "full");
    equivalent(&configured, dir.path());
}

#[test]
fn cached_caller_security_refreshes_when_only_a_helper_body_changes() {
    let dir = fixture();
    let path = dir.path().join(".brain/snapshot.json");
    fs::write(
        dir.path().join("src/a.rs"),
        r#"pub fn index(request: laravel::http::Request) {
    let value = request.input("q");
    let _ = crate::service::render(value);
}
"#,
    )
    .unwrap();
    let service = r#"pub fn run() {}
pub fn extra() {}
pub fn render(value: String) -> axum::response::Html<String> {
    axum::response::Html(String::from("safe"))
}
"#;
    fs::write(dir.path().join("src/service.rs"), service).unwrap();
    let first = store::rescan(dir.path(), &path).unwrap();
    assert!(
        !first
            .graph
            .nodes
            .iter()
            .any(|n| n.data["security"].to_string().contains("XSS_DIRECT_OUTPUT"))
    );
    fs::write(
        dir.path().join("src/service.rs"),
        service.replace("String::from(\"safe\")", "value"),
    )
    .unwrap();
    let second = store::rescan(dir.path(), &path).unwrap();
    assert_eq!(second.manifest["analysis"]["mode"], "incremental");
    assert!(
        second
            .graph
            .nodes
            .iter()
            .any(|n| n.kind == "route"
                && n.data["security"].to_string().contains("XSS_DIRECT_OUTPUT"))
    );
    equivalent(&second, dir.path());
}

#[test]
fn content_hashes_detect_edits_with_unchanged_mtime_and_refresh_source_lines() {
    let dir = fixture();
    let path = dir.path().join(".brain/snapshot.json");
    store::rescan(dir.path(), &path).unwrap();
    let file = dir.path().join("src/a.rs");
    let mtime = fs::metadata(&file).unwrap().modified().unwrap();
    fs::write(&file, "\n\npub fn index() { crate::service::run(); }").unwrap();
    fs::File::options()
        .write(true)
        .open(&file)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(mtime))
        .unwrap();
    let changed = store::rescan(dir.path(), &path).unwrap();
    assert_eq!(changed.manifest["analysis"]["mode"], "incremental");
    assert_eq!(
        changed
            .graph
            .nodes
            .iter()
            .find(|n| n.id == "fn::crate::a::index")
            .unwrap()
            .data["startLine"],
        3
    );
    equivalent(&changed, dir.path());
}

#[test]
fn parse_failure_preserves_snapshot_and_cache_recovery_matches_cold() {
    let dir = fixture();
    let path = dir.path().join(".brain/snapshot.json");
    store::rescan(dir.path(), &path).unwrap();
    let bytes = fs::read(&path).unwrap();
    fs::write(dir.path().join("src/a.rs"), "pub fn index(").unwrap();
    assert!(store::rescan(dir.path(), &path).is_err());
    assert_eq!(fs::read(&path).unwrap(), bytes);
    fs::write(
        dir.path().join("src/a.rs"),
        "pub fn index() { crate::service::extra(); }",
    )
    .unwrap();
    equivalent(&store::rescan(dir.path(), &path).unwrap(), dir.path());
    fs::write(&path, "corrupt cache").unwrap();
    let recovered = store::rescan(dir.path(), &path).unwrap();
    assert_eq!(recovered.manifest["analysis"]["mode"], "full");
    equivalent(&recovered, dir.path());
    let forced = store::rescan_with_options(dir.path(), &path, None, true).unwrap();
    assert_eq!(forced.manifest["analysis"]["mode"], "full");
    equivalent(&forced, dir.path());
}

#[test]
fn macro_definition_edits_invalidate_other_files_and_resolved_notes_disappear() {
    let dir = fixture();
    let path = dir.path().join(".brain/snapshot.json");
    let root = dir.path().join("src/lib.rs");
    let original = fs::read_to_string(&root).unwrap();
    fs::write(
        &root,
        format!("#[macro_export] macro_rules! work {{()=>{{crate::service::run()}};}} {original}"),
    )
    .unwrap();
    fs::write(
        dir.path().join("src/a.rs"),
        "pub fn index() { crate::work!(); }",
    )
    .unwrap();
    store::rescan(dir.path(), &path).unwrap();
    fs::write(
        &root,
        format!(
            "#[macro_export] macro_rules! work {{()=>{{crate::service::extra()}};}} {original}"
        ),
    )
    .unwrap();
    let updated = store::rescan(dir.path(), &path).unwrap();
    assert_eq!(updated.manifest["analysis"]["mode"], "full");
    assert!(
        updated
            .graph
            .edges
            .iter()
            .any(|e| e.source == "fn::crate::a::index" && e.target == "fn::crate::service::extra")
    );
    equivalent(&updated, dir.path());
    fs::write(dir.path().join("src/a.rs"), "pub fn index() { opaque!(); }").unwrap();
    let opaque = store::rescan(dir.path(), &path).unwrap();
    assert!(
        opaque
            .diagnostics
            .iter()
            .any(|d| d["code"] == "opaque_macro")
    );
    fs::write(
        dir.path().join("src/a.rs"),
        "pub fn index() { crate::work!(); }",
    )
    .unwrap();
    let resolved = store::rescan(dir.path(), &path).unwrap();
    assert!(
        !resolved
            .diagnostics
            .iter()
            .any(|d| d["code"] == "opaque_macro")
    );
    equivalent(&resolved, dir.path());
}
