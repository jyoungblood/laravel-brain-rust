use laravel_brain::{graph::Scan, incremental, scan, store};
use std::{fs, path::Path};
fn project() -> tempfile::TempDir {
    let p = tempfile::tempdir().unwrap();
    for d in ["src", "src/handlers"] {
        fs::create_dir_all(p.path().join(d)).unwrap();
    }
    fs::write(p.path().join("Cargo.toml"),"[package]\nname='scoped-parity'\nversion='0.1.0'\nedition='2024'\n[dependencies]\nlaravel-rust='=0.2.0'\n").unwrap();
    fs::write(p.path().join("src/lib.rs"),"pub mod service;pub mod handlers {pub mod a;pub mod b;}use laravel::routing::Router;pub fn routes(route:&mut Router){route.get(\"/a\",handlers::a::index);route.get(\"/b\",handlers::b::index);}").unwrap();
    for name in ["a", "b"] {
        fs::write(
            p.path().join(format!("src/handlers/{name}.rs")),
            "pub fn index(){crate::service::run();}",
        )
        .unwrap();
    }
    fs::write(
        p.path().join("src/service.rs"),
        "pub fn run(){}pub fn log(){}",
    )
    .unwrap();
    p
}
fn equal(s: &Scan, p: &Path) {
    let fresh = scan(p).unwrap();
    assert_eq!(s.graph.nodes, fresh.graph.nodes);
    assert_eq!(s.graph.edges, fresh.graph.edges);
    assert_eq!(s.sources, fresh.sources);
    assert_eq!(s.diagnostics, fresh.diagnostics);
    assert_eq!(
        s.tabs.keys().collect::<Vec<_>>(),
        fresh.tabs.keys().collect::<Vec<_>>()
    );
    for (id, g) in &s.tabs {
        assert_eq!(g.nodes, fresh.tabs[id].nodes);
        assert_eq!(g.edges, fresh.tabs[id].edges);
    }
}
// Upstream: ScopedRebuildTest.php | refuses that same edit when the caller normalised the path
#[test]
fn normalized_symlink_scope_cannot_hide_changed_call() {
    let p = project();
    let wrapper = tempfile::tempdir().unwrap();
    let link = wrapper.path().join("link");
    std::os::unix::fs::symlink(p.path(), &link).unwrap();
    let old = scan(&link).unwrap();
    let file = p.path().join("src/handlers/a.rs").canonicalize().unwrap();
    fs::write(&file, "pub fn index(){crate::service::log();}").unwrap();
    assert!(incremental::scoped_rebuild(&link, &[file], &old).is_err());
}
// Upstream: ScopedRebuildTest.php | refuses a scope naming a file that is not there
#[test]
fn missing_scope_is_rejected() {
    let p = project();
    let old = scan(p.path()).unwrap();
    assert!(incremental::scoped_rebuild(p.path(), &[p.path().join("src/gone.rs")], &old).is_err());
}
// Upstream: ScopedRebuildTest.php | refuses a scope naming a file outside the project
#[test]
fn outside_scope_is_rejected() {
    let p = project();
    let outside = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("other.rs"), "pub fn other(){}").unwrap();
    let old = scan(p.path()).unwrap();
    assert!(
        incremental::scoped_rebuild(p.path(), &[outside.path().join("other.rs")], &old).is_err()
    );
}
// Upstream: ScopedRebuildTest.php | refuses an empty scope
#[test]
fn empty_scope_is_rejected() {
    let p = project();
    let old = scan(p.path()).unwrap();
    assert!(incremental::scoped_rebuild(p.path(), &[], &old).is_err());
}
// Upstream: ScopedRebuildTest.php | still rebuilds scoped for a file the graph attributes nothing to
#[test]
fn unowned_source_edit_does_not_refuse_valid_scope() {
    let p = project();
    let file = p.path().join("src/unlinked.rs");
    fs::write(&file, "pub struct Unreached{pub name:String}").unwrap();
    let old = scan(p.path()).unwrap();
    assert!(
        !old.graph
            .nodes
            .iter()
            .any(|n| n.data["file"] == "src/unlinked.rs")
    );
    fs::write(&file, "pub struct Unreached{pub title:String}").unwrap();
    let new = incremental::scoped_rebuild(p.path(), &[file], &old).unwrap();
    equal(&new, p.path());
}
// Upstream: ScopedRebuildTest.php | refuses an edit that added a call inside a file declaring no controller
#[test]
fn new_service_call_refuses_narrow_merge() {
    let p = project();
    let old = scan(p.path()).unwrap();
    let file = p.path().join("src/service.rs");
    fs::write(&file, "pub fn run(){log();}pub fn log(){}").unwrap();
    assert!(incremental::scoped_rebuild(p.path(), &[file], &old).is_err());
}
// Upstream: ScopedRebuildTest.php | rebuilds a non-controller file through the chain that reaches it
#[test]
fn service_body_is_rebuilt_with_unchanged_call_graph() {
    let p = project();
    let old = scan(p.path()).unwrap();
    let file = p.path().join("src/service.rs");
    fs::write(&file, "pub fn run(){let doubled=1+1;}pub fn log(){}").unwrap();
    let new = incremental::scoped_rebuild(p.path(), &[file], &old).unwrap();
    assert_ne!(new.graph.nodes, old.graph.nodes);
    assert_eq!(new.manifest["analysis"]["mode"], "incremental");
    equal(&new, p.path());
}
// Upstream: ScopedRebuildTest.php | refuses when a file the previous build could not parse comes back
// Port: Rust rejects malformed scans atomically; recovery compares against the retained last-good graph.
#[test]
fn corrected_parse_with_new_edges_refuses_narrow_merge() {
    let p = project();
    let file = p.path().join("src/service.rs");
    let store = p.path().join("snapshot.json");
    let old = store::rescan(p.path(), &store).unwrap();
    fs::write(&file, "pub fn run( { }").unwrap();
    assert!(store::rescan(p.path(), &store).is_err());
    assert_eq!(store::load(&store).unwrap().graph.edges, old.graph.edges);
    fs::write(&file, "pub fn run(){log();}pub fn log(){}").unwrap();
    assert!(incremental::scoped_rebuild(p.path(), &[file], &old).is_err());
}
// Upstream: IncrementalAnalyzerTest.php | takes the scoped path for a change inside the configured source paths
// Port: Cargo's lib.path selects a nonstandard source root.
#[test]
fn configured_cargo_source_root_reuses_unchanged_functions() {
    let p = project();
    fs::rename(p.path().join("src"), p.path().join("code")).unwrap();
    let cargo = p.path().join("Cargo.toml");
    let text = fs::read_to_string(&cargo).unwrap();
    fs::write(cargo, format!("{text}\n[lib]\npath='code/lib.rs'\n")).unwrap();
    let path = p.path().join("snapshot.json");
    store::rescan(p.path(), &path).unwrap();
    fs::write(
        p.path().join("code/handlers/a.rs"),
        "pub fn index(){let noop=1;crate::service::run();}",
    )
    .unwrap();
    let new = store::rescan(p.path(), &path).unwrap();
    assert_eq!(new.manifest["analysis"]["mode"], "incremental");
    assert!(
        new.manifest["analysis"]["reusedFunctions"]
            .as_u64()
            .unwrap()
            > 0
    );
    equal(&new, p.path());
}
// Upstream: IncrementalAnalyzerTest.php | forces a full rebuild for a change outside the configured source paths
// Port: Cargo metadata is structural configuration and invalidates the whole analysis.
#[test]
fn configured_root_does_not_hide_configuration_changes() {
    let p = project();
    let path = p.path().join("snapshot.json");
    store::rescan(p.path(), &path).unwrap();
    let cargo = p.path().join("Cargo.toml");
    let text = fs::read_to_string(&cargo).unwrap();
    fs::write(
        cargo,
        format!("{text}\n[package.metadata.laravel-brain.cache-operations]\nenabled=false\n"),
    )
    .unwrap();
    let new = store::rescan(p.path(), &path).unwrap();
    assert_eq!(new.manifest["analysis"]["mode"], "full");
    equal(&new, p.path());
}
// Upstream: IncrementalMergeTest.php | reconstructs a full rebuild from cached graph + one changed file — incl. a cross-file job dispatch (the escaping case)
// Port: Rust indexes declared jobs before reachability; adding dispatch grows edges, not a duplicate job declaration.
#[test]
fn cross_file_dispatch_target_survives_merge() {
    let p = project();
    let root = p.path().join("src/lib.rs");
    fs::write(
        &root,
        format!(
            "{}pub mod jobs{{#[derive(laravel::queue::Queueable)]pub struct Demo;}}",
            fs::read_to_string(&root).unwrap()
        ),
    )
    .unwrap();
    let path = p.path().join("snapshot.json");
    let old = store::rescan(p.path(), &path).unwrap();
    fs::write(
        p.path().join("src/handlers/a.rs"),
        "pub fn index(){crate::service::run();laravel::queue::dispatch(crate::jobs::Demo);}",
    )
    .unwrap();
    let new = store::rescan(p.path(), &path).unwrap();
    assert!(new.graph.edges.len() > old.graph.edges.len());
    assert!(
        new.graph
            .edges
            .iter()
            .any(|e| e.source == "fn::crate::handlers::a::index"
                && e.target == "type::crate::jobs::Demo")
    );
    equal(&new, p.path());
}
