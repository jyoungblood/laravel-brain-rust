use laravel_brain::{graph::Scan, scan};
use std::fs;
fn project(body: &str) -> tempfile::TempDir {
    let p = tempfile::tempdir().unwrap();
    fs::create_dir(p.path().join("src")).unwrap();
    fs::write(
        p.path().join("Cargo.toml"),
        "[package]\nname='source-parity'\nversion='0.1.0'\n[dependencies]\nlaravel-rust='=0.2.0'\n",
    )
    .unwrap();
    fs::write(p.path().join("src/lib.rs"), body).unwrap();
    p
}
fn has_call(s: &Scan, from: &str, to: &str) -> bool {
    s.graph
        .edges
        .iter()
        .any(|e| e.source == format!("fn::crate::{from}") && e.target == format!("fn::crate::{to}"))
}
// Upstream: PhpFileParserResolutionTest.php | resolves a group-use imported class to its full FQCN
// Upstream: PhpFileParserResolutionTest.php | resolves an aliased import to the real class
// Upstream: PhpFileParserResolutionTest.php | resolves a same-namespace sibling against the current namespace
// Upstream: PhpFileParserResolutionTest.php | resolves a fully-qualified name consistently, without a leading backslash
// Port: Rust use groups, aliases, local sibling and crate-qualified paths all preserve one resolved function identity.
#[test]
fn parser_resolution_forms_reach_the_real_definitions() {
    let p = project(
        "mod models{pub fn user(){}pub fn order(){}}mod support{pub fn format(){}}mod billing{use crate::models::{user,order};use crate::support::format as fmt;fn sibling(){}pub fn run(){user();order();fmt();sibling();crate::support::format();}}",
    );
    let s = scan(p.path()).unwrap();
    for target in [
        "models::user",
        "models::order",
        "support::format",
        "billing::sibling",
    ] {
        assert!(has_call(&s, "billing::run", target), "{target}");
    }
}
// Upstream: PhpFileParserResolutionTest.php | does not abort on a semantically-invalid but parseable file (duplicate use alias)
#[test]
fn duplicate_use_alias_does_not_abort_or_guess_a_target() {
    let p = project(
        "mod a{pub fn same(){}}mod b{pub fn same(){}}use a::same;use b::same;fn run(){same();}",
    );
    let s = scan(p.path()).unwrap();
    assert!(s.graph.nodes.iter().any(|n| n.id == "fn::crate::run"));
    assert!(!has_call(&s, "run", "a::same"));
    assert!(!has_call(&s, "run", "b::same"));
}
// Upstream: PhpFileParserResolutionTest.php | is additive — the original node is untouched, toString() unchanged
#[test]
fn resolution_preserves_original_source_for_inspection() {
    let body = "mod a{pub fn real(){}}use a::real as alias;pub fn run(){alias();}";
    let p = project(body);
    let s = scan(p.path()).unwrap();
    assert!(has_call(&s, "run", "a::real"));
    assert_eq!(s.sources["src/lib.rs"], body);
}
// Upstream: PhpFileParserSharedCacheTest.php | re-parses a settled file after it is edited
// Upstream: PhpFileParserSharedCacheTest.php | does not cache a file edited within the current second
// Port: Rust source cache keys are content hashes; equal size/mtime edits must still change resolution.
#[test]
fn equal_length_same_timestamp_import_edit_never_serves_stale_calls() {
    let first = "mod a{pub fn run(){}}mod b{pub fn run(){}}use a::run as target;pub fn handler(){target();}";
    let second = first.replace("use a::", "use b::");
    assert_eq!(first.len(), second.len());
    let p = project(first);
    let path = p.path().join("src/lib.rs");
    let stamp = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
    let pin = || {
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_times(fs::FileTimes::new().set_modified(stamp))
            .unwrap()
    };
    pin();
    let a = scan(p.path()).unwrap();
    fs::write(&path, second).unwrap();
    pin();
    let b = scan(p.path()).unwrap();
    assert!(has_call(&a, "handler", "a::run"));
    assert!(has_call(&b, "handler", "b::run"));
    assert!(!has_call(&b, "handler", "a::run"));
}
