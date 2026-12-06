use laravel_brain::graph::source_paths::{
    ProjectFileIndex, SourceDirectories, cargo_packages, glob_directories,
};
use std::fs;
fn dirs() -> tempfile::TempDir {
    let r = tempfile::tempdir().unwrap();
    for dir in ["packages/billing/src", "packages/shipping/src", "src"] {
        fs::create_dir_all(r.path().join(dir)).unwrap();
    }
    r
}
// Upstream: SourceDirectoriesTest.php | keeps a path that names an existing directory
#[test]
fn keep_directory() {
    let r = dirs();
    assert_eq!(
        SourceDirectories::default().resolve(r.path(), &["packages/billing/src"]),
        ["packages/billing/src"]
    );
}
// Upstream: SourceDirectoriesTest.php | expands a glob pattern into every directory it matches
#[test]
fn expand_pattern() {
    let r = dirs();
    assert_eq!(
        SourceDirectories::default().resolve(r.path(), &["packages/*/src"]),
        ["packages/billing/src", "packages/shipping/src"]
    );
}
// Upstream: SourceDirectoriesTest.php | drops a path that does not exist
#[test]
fn missing_directory() {
    let r = dirs();
    assert_eq!(
        SourceDirectories::default().resolve(r.path(), &["absent", "packages/billing/src"]),
        ["packages/billing/src"]
    );
}
// Upstream: SourceDirectoriesTest.php | yields each directory once when patterns overlap
#[test]
fn overlapping_patterns() {
    let r = dirs();
    assert_eq!(
        SourceDirectories::default().resolve(r.path(), &["packages/*/src", "packages/billing/src"]),
        ["packages/billing/src", "packages/shipping/src"]
    );
}
// Upstream: SourceDirectoriesTest.php | answers whether a path sits inside one of the directories
#[test]
fn containment() {
    let r = dirs();
    assert!(SourceDirectories::contains(
        r.path(),
        &["packages/billing/src"],
        &r.path().join("packages/billing/src/model.rs")
    ));
    assert!(!SourceDirectories::contains(
        r.path(),
        &["packages/billing/src"],
        &r.path().join("config/app.rs")
    ));
}
// Upstream: SourceDirectoriesTest.php | anchors containment at the project root rather than matching a substring
#[test]
fn anchored_containment() {
    assert!(!SourceDirectories::contains(
        std::path::Path::new("/srv/src/project"),
        &["src"],
        std::path::Path::new("/srv/src/project/config/app.rs")
    ));
}
// Upstream: SourceDirectoriesTest.php | keeps the controller prefix while app is a source path
// Port: Rust's conventional src/http/handlers and src replace app/Http/Controllers and app.
#[test]
fn conventional_prefixes() {
    let r = dirs();
    assert_eq!(
        SourceDirectories::default().class_file_prefixes(r.path(), &["src"]),
        ["src/http/handlers/", "src/"]
    );
}
// Upstream: SourceDirectoriesTest.php | builds prefixes from the configured directories
#[test]
fn configured_prefixes() {
    let r = dirs();
    assert_eq!(
        SourceDirectories::default().class_file_prefixes(r.path(), &["packages/*/src"]),
        ["packages/billing/src/", "packages/shipping/src/"]
    );
}
// Upstream: SourceDirectoriesTest.php | reuses a resolved glob rather than scanning the tree again
#[test]
fn memoized_roots() {
    let r = dirs();
    let mut d = SourceDirectories::default();
    let first = d.resolve(r.path(), &["packages/*/src"]);
    fs::create_dir_all(r.path().join("packages/new/src")).unwrap();
    assert_eq!(d.resolve(r.path(), &["packages/*/src"]), first);
}
// Upstream: SourceDirectoriesTest.php | sees a directory that appeared once the memo is cleared
#[test]
fn clear_roots() {
    let r = dirs();
    let mut d = SourceDirectories::default();
    d.resolve(r.path(), &["packages/*/src"]);
    fs::create_dir_all(r.path().join("packages/new/src")).unwrap();
    d.clear();
    assert_eq!(d.resolve(r.path(), &["packages/*/src"]).len(), 3);
}
// Upstream: SourceDirectoriesTest.php | keeps separate answers for different roots and different patterns
#[test]
fn separate_roots() {
    let r = dirs();
    let empty = tempfile::tempdir().unwrap();
    let mut d = SourceDirectories::default();
    assert_eq!(d.resolve(r.path(), &["packages/*/src"]).len(), 2);
    assert_eq!(d.resolve(r.path(), &["packages/billing/src"]).len(), 1);
    assert!(d.resolve(empty.path(), &["packages/*/src"]).is_empty());
}
// Upstream: GlobDirectoriesTest.php | expands a wildcard into the directories that exist
#[test]
fn glob_directories_only() {
    let r = dirs();
    let paths = glob_directories(&r.path().join("packages/*/src"));
    assert_eq!(
        paths,
        [
            r.path().join("packages/billing/src"),
            r.path().join("packages/shipping/src")
        ]
    );
}
// Upstream: GlobDirectoriesTest.php | returns directories only, never files
#[test]
fn glob_ignores_files() {
    let r = dirs();
    fs::write(r.path().join("packages/billing/file.rs"), "").unwrap();
    assert_eq!(
        glob_directories(&r.path().join("packages/billing/*")),
        [r.path().join("packages/billing/src")]
    );
}
// Upstream: GlobDirectoriesTest.php | returns an empty array when nothing matches
#[test]
fn glob_absent() {
    let r = dirs();
    assert!(glob_directories(&r.path().join("absent/*")).is_empty());
}
// Upstream: GlobDirectoriesTest.php | expands a brace pattern where the platform defines GLOB_BRACE
// Port: Portable Rust expansion supports braces independently of libc's optional GLOB_BRACE.
#[test]
fn glob_braces() {
    let r = dirs();
    assert_eq!(
        glob_directories(&r.path().join("packages/{billing,shipping}/src")),
        [
            r.path().join("packages/billing/src"),
            r.path().join("packages/shipping/src")
        ]
    );
}
// Upstream: ProjectFileIndexTest.php | honours the caller's directory precedence
#[test]
fn file_precedence() {
    let r = dirs();
    for d in ["src", "packages/billing/src"] {
        fs::write(r.path().join(d).join("Thing.rs"), "").unwrap();
    }
    let mut index = ProjectFileIndex::default();
    assert_eq!(
        index.find_file(r.path(), &["src", "packages/billing/src"], "Thing.rs"),
        Some(r.path().join("src/Thing.rs"))
    );
    assert_eq!(
        index.find_file(r.path(), &["packages/billing/src", "src"], "Thing.rs"),
        Some(r.path().join("packages/billing/src/Thing.rs"))
    );
}
// Upstream: ProjectFileIndexTest.php | finds files in nested directories and reports misses as null
#[test]
fn nested_files() {
    let r = dirs();
    fs::create_dir(r.path().join("src/nested")).unwrap();
    fs::write(r.path().join("src/nested/Deep.rs"), "").unwrap();
    let mut i = ProjectFileIndex::default();
    assert_eq!(
        i.find_file(r.path(), &["src"], "Deep.rs"),
        Some(r.path().join("src/nested/Deep.rs"))
    );
    assert_eq!(i.find_file(r.path(), &["src"], "Missing.rs"), None);
    assert_eq!(i.find_file(r.path(), &["absent"], "Deep.rs"), None);
}
// Upstream: ProjectFileIndexTest.php | sees files added after a previous build once cleared
#[test]
fn file_index_clear() {
    let r = dirs();
    let mut i = ProjectFileIndex::default();
    assert_eq!(i.find_file(r.path(), &["src"], "Late.rs"), None);
    fs::write(r.path().join("src/Late.rs"), "").unwrap();
    assert_eq!(i.find_file(r.path(), &["src"], "Late.rs"), None);
    i.clear();
    assert_eq!(
        i.find_file(r.path(), &["src"], "Late.rs"),
        Some(r.path().join("src/Late.rs"))
    );
}
fn packages() -> tempfile::TempDir {
    let r = dirs();
    fs::write(r.path().join("Cargo.toml"),"[package]\nname='app'\nversion='0.1.0'\n[dependencies]\nshop={package='billing',path='packages/billing'}\nregular='1'\nblog={path='packages/blog'}\n").unwrap();
    fs::write(
        r.path().join("src/lib.rs"),
        "pub fn handler(){shop::serve();}",
    )
    .unwrap();
    for (name, code) in [
        (
            "billing",
            "pub fn serve(){crate::internal();}fn internal(){}",
        ),
        ("blog", "pub fn article(){}"),
    ] {
        fs::create_dir_all(r.path().join(format!("packages/{name}/src"))).unwrap();
        fs::write(
            r.path().join(format!("packages/{name}/Cargo.toml")),
            format!("[package]\nname='{name}'\nversion='0.1.0'\n"),
        )
        .unwrap();
        fs::write(r.path().join(format!("packages/{name}/src/lib.rs")), code).unwrap();
    }
    r
}
// Upstream: ComposerPsr4MapTest.php | maps the namespaces declared in the root composer.json
// Port: Cargo's selected crate namespace and explicit library source root replace Composer PSR-4.
#[test]
fn root_package() {
    let r = packages();
    let p = cargo_packages(r.path());
    assert_eq!(p[0].namespace, "crate");
    assert_eq!(
        p[0].entry,
        r.path().canonicalize().unwrap().join("src/lib.rs")
    );
}
// Upstream: ComposerPsr4MapTest.php | maps a local package installed from a path repository
#[test]
fn local_package() {
    let r = packages();
    let p = cargo_packages(r.path());
    let shop = p.iter().find(|p| p.namespace == "shop").unwrap();
    assert_eq!(
        shop.directory,
        r.path().canonicalize().unwrap().join("packages/billing")
    );
    let s = laravel_brain::scan(r.path()).unwrap();
    assert!(
        s.graph
            .edges
            .iter()
            .any(|e| e.source == "fn::crate::handler" && e.target == "fn::shop::serve")
    );
    assert!(
        s.graph
            .edges
            .iter()
            .any(|e| e.source == "fn::shop::serve" && e.target == "fn::shop::internal")
    );
}
// Upstream: ComposerPsr4MapTest.php | leaves regular vendor dependencies out of the map
#[test]
fn registry_dependency_excluded() {
    let r = packages();
    assert!(
        !cargo_packages(r.path())
            .iter()
            .any(|p| p.namespace == "regular")
    );
}
// Upstream: ComposerPsr4MapTest.php | reads a path repository package that installed.json does not list
// Port: Declared local path dependencies are read without Cargo.lock, building, or registry installation.
#[test]
fn fresh_checkout_path() {
    let r = packages();
    assert!(!r.path().join("Cargo.lock").exists());
    assert!(
        cargo_packages(r.path())
            .iter()
            .any(|p| p.namespace == "blog")
    );
    let s = laravel_brain::scan(r.path()).unwrap();
    assert!(s.graph.nodes.iter().any(|n| n.id == "fn::blog::article"));
}
// Upstream: ComposerPsr4MapTest.php | returns an empty map for a directory with no composer.json
#[test]
fn missing_manifest() {
    let r = tempfile::tempdir().unwrap();
    assert!(cargo_packages(r.path()).is_empty());
}
// Upstream: PhpFileParserSharedCacheTest.php | parses a settled file once across parser instances
// Port: A scan's module readers/analyzers share a per-build syn AST cache; no process-global non-Send AST crosses analysis threads.
#[test]
fn shared_ast_parsed_once() {
    let r = dirs();
    fs::write(
        r.path().join("Cargo.toml"),
        "[package]\nname='shared'\nversion='0.1.0'\n",
    )
    .unwrap();
    fs::write(r.path().join("src/lib.rs"),"#[path=\"shared.rs\"]mod left;#[path=\"shared.rs\"]mod right;fn handler(){left::run();right::run();}").unwrap();
    fs::write(r.path().join("src/shared.rs"), "pub fn run(){}").unwrap();
    let s = laravel_brain::scan(r.path()).unwrap();
    assert_eq!(s.graph.meta["parsedSourceFiles"], 2);
    for id in ["fn::crate::left::run", "fn::crate::right::run"] {
        assert!(s.graph.nodes.iter().any(|n| n.id == id));
    }
}
#[test]
fn local_dependency_edit_updates_cached_call_graph() {
    let r = packages();
    let path = r.path().join("graph.json");
    laravel_brain::store::rescan(r.path(), &path).unwrap();
    fs::write(
        r.path().join("packages/billing/src/lib.rs"),
        "pub fn serve(){crate::replacement();}fn replacement(){}",
    )
    .unwrap();
    let cached = laravel_brain::store::rescan(r.path(), &path).unwrap();
    let fresh = laravel_brain::scan(r.path()).unwrap();
    assert_eq!(cached.graph.edges, fresh.graph.edges);
    assert!(
        cached
            .graph
            .edges
            .iter()
            .any(|e| e.source == "fn::shop::serve" && e.target == "fn::shop::replacement")
    );
    assert!(
        !cached
            .graph
            .nodes
            .iter()
            .any(|n| n.id == "fn::shop::internal")
    );
}
#[test]
fn declared_vendor_path_dependency_refreshes_without_scanning_other_vendor_crates() {
    let r = packages();
    fs::rename(r.path().join("packages/billing"), r.path().join("billing")).unwrap();
    fs::create_dir(r.path().join("vendor")).unwrap();
    fs::rename(r.path().join("billing"), r.path().join("vendor/billing")).unwrap();
    let cargo = r.path().join("Cargo.toml");
    fs::write(
        &cargo,
        fs::read_to_string(&cargo)
            .unwrap()
            .replace("packages/billing", "vendor/billing"),
    )
    .unwrap();
    let snapshot = r.path().join("graph.json");
    let old = laravel_brain::store::rescan(r.path(), &snapshot).unwrap();
    assert!(old.graph.nodes.iter().any(|n| n.id == "fn::shop::internal"));
    fs::write(
        r.path().join("vendor/billing/src/lib.rs"),
        "pub fn serve(){replacement();}fn replacement(){}",
    )
    .unwrap();
    let new = laravel_brain::store::rescan(r.path(), &snapshot).unwrap();
    assert!(
        new.graph
            .nodes
            .iter()
            .any(|n| n.id == "fn::shop::replacement")
    );
    assert!(!new.graph.nodes.iter().any(|n| n.id == "fn::shop::internal"));
}
#[test]
fn external_path_dependency_is_not_silently_read() {
    let r = packages();
    let outside = tempfile::tempdir().unwrap();
    fs::create_dir(outside.path().join("src")).unwrap();
    fs::write(
        outside.path().join("Cargo.toml"),
        "[package]\nname='outside'\nversion='0.1.0'\n",
    )
    .unwrap();
    fs::write(outside.path().join("src/lib.rs"), "pub fn private_code(){}").unwrap();
    let cargo = r.path().join("Cargo.toml");
    fs::write(
        &cargo,
        fs::read_to_string(&cargo).unwrap()
            + &format!("outside={{path={:?}}}\n", outside.path().to_string_lossy()),
    )
    .unwrap();
    assert!(
        !cargo_packages(r.path())
            .iter()
            .any(|p| p.namespace == "outside")
    );
    let s = laravel_brain::scan(r.path()).unwrap();
    assert!(!s.graph.nodes.iter().any(|n| n.id.contains("private_code")));
}
#[test]
fn workspace_inherited_dependency_and_explicit_lib_path() {
    let r = packages();
    let cargo = r.path().join("Cargo.toml");
    fs::write(
        &cargo,
        fs::read_to_string(&cargo).unwrap()
            + "\n[workspace.dependencies]\nblog={path='packages/blog'}\n",
    )
    .unwrap();
    let billing = r.path().join("packages/billing");
    fs::rename(billing.join("src/lib.rs"), billing.join("src/custom.rs")).unwrap();
    fs::write(billing.join("Cargo.toml"),"[package]\nname='billing'\nversion='0.1.0'\n[lib]\npath='src/custom.rs'\n[dependencies]\nblog={workspace=true}\n").unwrap();
    fs::write(
        billing.join("src/custom.rs"),
        "pub fn serve(){blog::article();}",
    )
    .unwrap();
    let s = laravel_brain::scan(r.path()).unwrap();
    assert!(
        s.graph
            .edges
            .iter()
            .any(|e| e.source == "fn::shop::serve" && e.target == "fn::blog::article")
    );
}
