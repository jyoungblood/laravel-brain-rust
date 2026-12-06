use laravel_brain::scan;
use std::fs;
fn fixture() -> tempfile::TempDir {
    let r = tempfile::tempdir().unwrap();
    fs::create_dir(r.path().join("src")).unwrap();
    fs::write(
        r.path().join("Cargo.toml"),
        "[package]\nname='facades'\nversion='0.1.0'\nedition='2024'\n",
    )
    .unwrap();
    fs::write(r.path().join("src/lib.rs"),"pub struct OrdinaryService;impl OrdinaryService{pub fn run(){}}pub struct UserNamedFacade;impl UserNamedFacade{pub fn run(){OrdinaryService::run();}}pub fn handler(){UserNamedFacade::run();}").unwrap();
    r
}
// Upstream: FacadeAnalyzerTest.php | does not register non-facade classes
// Port: Rust has ordinary modules/static wrappers, not PHP magic Facade subclasses; naming a type Facade must not invent a facade registry entry.
#[test]
fn no_false_facade_classification() {
    let r = fixture();
    let s = scan(r.path()).unwrap();
    assert!(
        s.graph
            .nodes
            .iter()
            .any(|n| n.data["fqcn"] == "crate::OrdinaryService")
    );
    assert!(!s.graph.nodes.iter().any(|n| n.kind == "facade"));
}
#[test]
fn rust_static_facade_wrappers_retain_actual_call_chain() {
    let r = fixture();
    let s = scan(r.path()).unwrap();
    for (from, to) in [
        ("fn::crate::handler", "fn::crate::UserNamedFacade::run"),
        (
            "fn::crate::UserNamedFacade::run",
            "fn::crate::OrdinaryService::run",
        ),
    ] {
        assert!(
            s.graph
                .edges
                .iter()
                .any(|e| e.source == from && e.target == to)
        );
    }
}
