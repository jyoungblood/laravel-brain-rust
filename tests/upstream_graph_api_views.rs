use laravel_brain::{graph::Scan, scan};
use std::fs;
fn fixture(
    seeds: &[&str],
    settings: &str,
    registrations: &str,
    files: &[(&str, &str)],
) -> tempfile::TempDir {
    let r = tempfile::tempdir().unwrap();
    fs::create_dir(r.path().join("src")).unwrap();
    fs::write(r.path().join("Cargo.toml"),format!("[package]\nname='views-fixture'\nversion='0.1.0'\nedition='2024'\n[dependencies]\nlaravel-rust='=0.2.0'\n{settings}")).unwrap();
    let calls = seeds
        .iter()
        .map(|s| format!("laravel::view::view({s:?},());"))
        .collect::<String>();
    fs::write(r.path().join("src/lib.rs"),format!("fn handler(){{{calls}}}fn configure(views:&mut laravel::view::ViewConfig){{{registrations}}}")).unwrap();
    for (path, body) in files {
        let file = r.path().join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, body).unwrap();
    }
    r
}
fn composition(seed: &[&str]) -> Scan {
    let r = fixture(
        seed,
        "",
        "",
        &[
            (
                "resources/views/dashboard.html",
                r#"{% include "partials.header" %}{% import "components.card" as card %}{% from "components.alert.error" import alert %}{% include ["components.menu", "components.menu.index"] %}{% include "missing.partial" %}{% extends "layouts.app" %}{% include "pkg::widget" %}"#,
            ),
            (
                "resources/views/partials/header.html",
                r#"{% include "components.logo" %}"#,
            ),
            (
                "resources/views/components/card.html",
                r#"{% include "components.button" %}"#,
            ),
            ("resources/views/components/button.html", "button"),
            ("resources/views/components/logo.html", "logo"),
            ("resources/views/components/alert/error.html", "error"),
            ("resources/views/components/menu/index.html", "menu"),
            (
                "resources/views/report.html",
                r#"{% for item in items %}{% include "partials.header" %}{% endfor %}{% if visible %}{% include "components.button" %}{% endif %}{% include ["missing.one", "components.logo"] %}{% include "components.card" %}{% import "components.card" as card %}"#,
            ),
            (
                "resources/views/cycle/loop-a.html",
                r#"{% include "cycle.loop-b" %}"#,
            ),
            (
                "resources/views/cycle/loop-b.html",
                r#"{% include "cycle.loop-a" %}"#,
            ),
            (
                "resources/views/sidebar.html",
                r#"{% include "components.button" %}"#,
            ),
            (
                "resources/views/orphan.html",
                r#"{% include "partials.header" %}"#,
            ),
        ],
    );
    scan(r.path()).unwrap()
}
fn views(s: &Scan) -> Vec<&str> {
    s.graph
        .nodes
        .iter()
        .filter(|n| n.kind == "view")
        .filter_map(|n| n.data["view"].as_str())
        .collect()
}
fn edge(s: &Scan, from: &str, to: &str) -> bool {
    s.graph.edges.iter().any(|e| {
        e.source == format!("view::template::{from}")
            && e.target == format!("view::template::{to}")
            && e.kind == "view-to-view"
            && e.label == "renders"
    })
}
// Upstream: BladeViewAnalyzerTest.php | maps @include and <x-...> references that resolve to a real Blade file
// Port: Laravel Rust uses Jinja includes/imported macros instead of Blade directives/component tags.
#[test]
fn included_components() {
    let s = composition(&["dashboard"]);
    for v in [
        "partials.header",
        "components.card",
        "components.alert.error",
    ] {
        assert!(views(&s).contains(&v), "{v}");
    }
}
// Upstream: BladeViewAnalyzerTest.php | resolves a <x-...> tag to its folder-index view when that is the real file
// Port: Jinja include fallback lists explicitly name the folder-index candidate.
#[test]
fn folder_index() {
    let s = composition(&["dashboard"]);
    assert!(views(&s).contains(&"components.menu.index"));
    assert!(!views(&s).contains(&"components.menu"));
}
// Upstream: BladeViewAnalyzerTest.php | does not link a reference with no matching Blade file, nor a namespaced tag
#[test]
fn missing_references() {
    let s = composition(&["dashboard"]);
    for v in ["missing.partial", "layouts.app", "pkg::widget"] {
        assert!(!views(&s).contains(&v), "{v}");
    }
}
// Upstream: BladeViewAnalyzerTest.php | parses referenced view names purely from source, offering both component forms
// Port: Source-only Jinja include fallback list offers literal candidates; dynamic targets and non-view tags are skipped.
#[test]
fn source_names() {
    let r = fixture(
        &["page"],
        "",
        "",
        &[
            (
                "resources/views/page.html",
                r#"{% include "a.b" %}{% include ["components.foo.bar", "components.foo.bar.index"] %}{% include computed %}<x-slot/><x-pkg::widget/>"#,
            ),
            ("resources/views/a/b.html", ""),
            ("resources/views/components/foo/bar.html", ""),
            ("resources/views/components/foo/bar/index.html", ""),
        ],
    );
    let s = scan(r.path()).unwrap();
    for v in ["a.b", "components.foo.bar", "components.foo.bar.index"] {
        assert!(views(&s).contains(&v));
    }
    for v in ["components.slot", "components.pkg::widget"] {
        assert!(!views(&s).contains(&v));
    }
    assert!(
        s.diagnostics
            .iter()
            .any(|d| d["code"] == "dynamic_template_dependency")
    );
}
// Upstream: BladeViewAnalyzerTest.php | wires transitive view → view "renders" edges from a rendered view
#[test]
fn transitive() {
    let s = composition(&["dashboard"]);
    assert!(edge(&s, "dashboard", "components.card"));
    assert!(edge(&s, "components.card", "components.button"));
    assert!(edge(&s, "partials.header", "components.logo"));
}
// Upstream: BladeViewAnalyzerTest.php | links @each, @includeWhen and @includeFirst targets
// Port: Jinja for/if blocks and include fallback lists are the native equivalents.
#[test]
fn conditional_and_fallback() {
    let s = composition(&["report"]);
    for v in ["partials.header", "components.button", "components.logo"] {
        assert!(views(&s).contains(&v));
    }
    assert!(!views(&s).contains(&"missing.one"));
}
// Upstream: BladeViewAnalyzerTest.php | does not duplicate a child referenced by both @include and <x-...>
#[test]
fn duplicate_child() {
    let s = composition(&["report"]);
    assert_eq!(
        views(&s)
            .iter()
            .filter(|v| **v == "components.card")
            .count(),
        1
    );
}
// Upstream: BladeViewAnalyzerTest.php | terminates and links both edges on a view cycle
#[test]
fn view_cycle() {
    let s = composition(&["cycle.loop-a"]);
    assert!(edge(&s, "cycle.loop-a", "cycle.loop-b"));
    assert!(edge(&s, "cycle.loop-b", "cycle.loop-a"));
}
// Upstream: BladeViewAnalyzerTest.php | reaches a shared child from more than one seed view without duplicating it
#[test]
fn shared_child() {
    let s = composition(&["dashboard", "sidebar"]);
    assert_eq!(
        views(&s)
            .iter()
            .filter(|v| **v == "components.button")
            .count(),
        1
    );
    assert!(edge(&s, "components.card", "components.button"));
    assert!(edge(&s, "sidebar", "components.button"));
}
// Upstream: BladeViewAnalyzerTest.php | does not create nodes for views that no rendered view reaches
#[test]
fn orphan() {
    let s = composition(&["dashboard"]);
    assert!(!views(&s).contains(&"orphan"));
    assert!(views(&s).contains(&"dashboard"));
    assert!(views(&s).contains(&"components.button"));
}
fn packaged(settings: &str) -> Scan {
    let r = fixture(
        &["orders.index"],
        settings,
        "",
        &[
            (
                "packages/orders/resources/views/orders/index.html",
                r#"{% include "orders.row" %}{% include "invoices.line" %}{% include "orders.missing" %}"#,
            ),
            ("packages/orders/resources/views/orders/row.html", ""),
            ("packages/billing/resources/views/invoices/line.html", ""),
        ],
    );
    scan(r.path()).unwrap()
}
const PATHS: &str = "[package.metadata.laravel-brain]\nview-paths=['packages/*/resources/views']";
// Upstream: BladeViewAnalyzerTest.php | finds nothing in a packaged application while the default resources/views path is used
#[test]
fn default_roots() {
    let s = packaged("");
    assert!(!s.graph.edges.iter().any(|e| e.kind == "view-to-view"));
    assert!(
        s.diagnostics
            .iter()
            .any(|d| d["code"] == "unresolved_template")
    );
}
// Upstream: BladeViewAnalyzerTest.php | scans every view root a glob pattern matches
#[test]
fn glob_roots() {
    let s = packaged(PATHS);
    assert!(edge(&s, "orders.index", "orders.row"));
}
// Upstream: BladeViewAnalyzerTest.php | links an include that resolves under a different view root
#[test]
fn cross_root() {
    let s = packaged(PATHS);
    assert!(edge(&s, "orders.index", "invoices.line"));
}
// Upstream: BladeViewAnalyzerTest.php | still refuses an include with no matching Blade file under any root
#[test]
fn missing_all_roots() {
    let s = packaged(PATHS);
    assert!(!views(&s).contains(&"orders.missing"));
}
fn resolve(name: &str, settings: &str, registration: &str, paths: &[&str]) -> Option<String> {
    let files: Vec<_> = paths.iter().map(|p| (*p, "")).collect();
    let r = fixture(&[name], settings, registration, &files);
    let s = scan(r.path()).unwrap();
    s.graph
        .nodes
        .iter()
        .find(|n| n.kind == "view" && n.data["view"] == name)
        .and_then(|n| n.data["file"].as_str())
        .filter(|f| !f.is_empty())
        .map(str::to_owned)
}
// Upstream: ResolveBladePathTest.php | resolves module-style namespaced views under Modules/{studly}/resources/views
// Port: Rust namespace roots are explicitly registered by ViewConfig, not guessed from PHP module conventions.
#[test]
fn module_namespace() {
    assert_eq!(
        resolve(
            "blog::posts.index",
            "",
            r#"views.namespace("blog","Modules/Blog/resources/views");"#,
            &["Modules/Blog/resources/views/posts/index.html"]
        ),
        Some("Modules/Blog/resources/views/posts/index.html".into())
    );
}
// Upstream: ResolveBladePathTest.php | resolves namespaced views under resources/views/vendor/{hint}
#[test]
fn vendor_override() {
    assert_eq!(
        resolve(
            "acme::widget",
            "",
            r#"views.namespace("acme","packages/acme/resources/views");"#,
            &["resources/views/vendor/acme/widget.html"]
        ),
        Some("resources/views/vendor/acme/widget.html".into())
    );
}
// Upstream: ResolveBladePathTest.php | falls back to scanning Modules/*/resources/views when studly folder name differs
// Port: Rust explicitly maps namespaces to directories; a custom folder need not match its namespace.
#[test]
fn custom_module_folder() {
    assert_eq!(
        resolve(
            "blog::home",
            "",
            r#"views.namespace("blog","Modules/CustomBlog/resources/views");"#,
            &["Modules/CustomBlog/resources/views/home.html"]
        ),
        Some("Modules/CustomBlog/resources/views/home.html".into())
    );
}
const ROOTFILES: &[&str] = &[
    "packages/alpha/resources/views/orders/index.html",
    "packages/shipping/resources/views/orders/index.html",
    "packages/alpha/resources/views/reports/daily.html",
];
// Upstream: ResolveBladePathTest.php | resolves a view that only one configured root holds
#[test]
fn unique_root() {
    assert_eq!(
        resolve("reports.daily", PATHS, "", ROOTFILES),
        Some("packages/alpha/resources/views/reports/daily.html".into())
    );
}
// Upstream: ResolveBladePathTest.php | refuses to guess when more than one root holds the same view
#[test]
fn ambiguous_root() {
    assert_eq!(resolve("orders.index", PATHS, "", ROOTFILES), None);
}
// Upstream: ResolveBladePathTest.php | lets a namespace hint pick the root it names
#[test]
fn namespace_root() {
    assert_eq!(
        resolve(
            "shipping::orders.index",
            PATHS,
            r#"views.namespace("shipping","packages/shipping/resources/views");"#,
            ROOTFILES
        ),
        Some("packages/shipping/resources/views/orders/index.html".into())
    );
}
// Upstream: ResolveBladePathTest.php | takes the package half of a vendor-prefixed namespace hint
// Port: A native Rust namespace may be vendor-prefixed while pointing at a package's directory.
#[test]
fn vendor_namespace() {
    assert_eq!(
        resolve(
            "acme-shipping::orders.index",
            PATHS,
            r#"views.namespace("acme-shipping","packages/shipping/resources/views");"#,
            ROOTFILES
        ),
        Some("packages/shipping/resources/views/orders/index.html".into())
    );
}
// Upstream: ResolveBladePathTest.php | does not accept a root whose name merely starts the hint
#[test]
fn namespace_not_prefix() {
    assert_eq!(
        resolve(
            "alpha-pro::orders.index",
            PATHS,
            r#"views.namespace("alpha","packages/alpha/resources/views");"#,
            ROOTFILES
        ),
        None
    );
}
// Upstream: ResolveBladePathTest.php | matches a hint against whole path segments, not a substring of the root
#[test]
fn namespace_exact() {
    assert_eq!(
        resolve(
            "alpha::orders.index",
            PATHS,
            r#"views.namespace("alpha","packages/alpha/resources/views");views.namespace("alpha-pro","packages/alpha-pro/resources/views");"#,
            &[
                "packages/alpha/resources/views/orders/index.html",
                "packages/alpha-pro/resources/views/orders/index.html"
            ]
        ),
        Some("packages/alpha/resources/views/orders/index.html".into())
    );
}
#[test]
fn namespace_chain_and_with_views_closure() {
    let r = fixture(
        &["second::home", "closure::home"],
        "",
        r#"views.namespace("first","resources/first").namespace("second","resources/second");laravel::foundation::Application::configure().with_views(|v, config|{v.namespace("closure","resources/closure");});"#,
        &[
            ("resources/second/home.html", ""),
            ("resources/closure/home.html", ""),
        ],
    );
    let s = scan(r.path()).unwrap();
    for (name, file) in [
        ("second::home", "resources/second/home.html"),
        ("closure::home", "resources/closure/home.html"),
    ] {
        assert_eq!(
            s.graph
                .nodes
                .iter()
                .find(|n| n.data["view"] == name)
                .unwrap()
                .data["file"],
            file
        );
    }
}
#[test]
fn embedded_package_template_is_read_from_source() {
    let r = fixture(
        &["billing::invoice"],
        "",
        "",
        &[
            (
                "packages/billing/resources/views/invoice.html",
                r#"{% include "billing::line" %}"#,
            ),
            ("packages/billing/resources/views/line.html", ""),
        ],
    );
    let cargo = r.path().join("Cargo.toml");
    fs::write(
        &cargo,
        fs::read_to_string(&cargo).unwrap() + "billing={path='packages/billing'}\n",
    )
    .unwrap();
    fs::create_dir_all(r.path().join("packages/billing/src")).unwrap();
    fs::write(
        r.path().join("packages/billing/Cargo.toml"),
        "[package]\nname='billing'\nversion='0.1.0'\n",
    )
    .unwrap();
    fs::write(r.path().join("packages/billing/src/lib.rs"),r#"pub struct Provider;impl laravel::foundation::ServiceProvider for Provider{fn register(&self,app:&mut laravel::container::Registrar){app.views().namespace("billing",laravel::embed!("resources/views"));}}"#).unwrap();
    let s = scan(r.path()).unwrap();
    assert!(edge(&s, "billing::invoice", "billing::line"));
    assert_eq!(
        s.graph
            .nodes
            .iter()
            .find(|n| n.data["view"] == "billing::invoice")
            .unwrap()
            .data["file"],
        "packages/billing/resources/views/invoice.html"
    );
    assert!(
        s.sources
            .contains_key("packages/billing/resources/views/invoice.html")
    );
}
#[test]
fn conflicting_namespace_sources_are_uncertain() {
    let r = fixture(
        &["ambiguous::home"],
        "",
        r#"if flag {views.namespace("ambiguous","resources/a");}else{views.namespace("ambiguous","resources/b");}"#,
        &[("resources/a/home.html", ""), ("resources/b/home.html", "")],
    );
    let s = scan(r.path()).unwrap();
    assert_eq!(
        s.graph
            .nodes
            .iter()
            .find(|n| n.data["view"] == "ambiguous::home")
            .unwrap()
            .data["file"],
        ""
    );
    assert!(
        s.diagnostics
            .iter()
            .any(|d| d["code"] == "unresolved_template")
    );
}
#[test]
fn package_template_edits_refresh_snapshot() {
    let r = fixture(
        &["package::home"],
        "",
        r#"views.namespace("package","packages/demo/resources/views");"#,
        &[
            (
                "packages/demo/resources/views/home.html",
                r#"{% include "package::old" %}"#,
            ),
            ("packages/demo/resources/views/old.html", ""),
            ("packages/demo/resources/views/new.html", ""),
        ],
    );
    let path = r.path().join("graph.json");
    let old = laravel_brain::store::rescan(r.path(), &path).unwrap();
    assert!(edge(&old, "package::home", "package::old"));
    fs::write(
        r.path().join("packages/demo/resources/views/home.html"),
        r#"{% include "package::new" %}"#,
    )
    .unwrap();
    let next = laravel_brain::store::rescan(r.path(), &path).unwrap();
    assert!(edge(&next, "package::home", "package::new"));
    assert!(!edge(&next, "package::home", "package::old"));
    assert_eq!(next.graph.edges, scan(r.path()).unwrap().graph.edges);
}
#[test]
fn vendored_namespace_edits_refresh() {
    let r = fixture(
        &["package::home"],
        "",
        r#"views . namespace ("package",r"vendor/templates");"#,
        &[
            (
                "vendor/templates/home.html",
                r#"{% include "package::old" %}"#,
            ),
            ("vendor/templates/old.html", ""),
            ("vendor/templates/new.html", ""),
        ],
    );
    let snapshot = r.path().join("graph.json");
    let old = laravel_brain::store::rescan(r.path(), &snapshot).unwrap();
    assert!(edge(&old, "package::home", "package::old"));
    fs::write(
        r.path().join("vendor/templates/home.html"),
        r#"{% include "package::new" %}"#,
    )
    .unwrap();
    let next = laravel_brain::store::rescan(r.path(), &snapshot).unwrap();
    assert!(edge(&next, "package::home", "package::new"));
    assert!(!edge(&next, "package::home", "package::old"));
}

#[test]
fn configured_vendored_views_refresh() {
    let r = fixture(
        &["home"],
        "[package.metadata.laravel-brain]\nview-paths=['vendor/*/views']",
        "",
        &[
            ("vendor/demo/views/home.html", r#"{% include "old" %}"#),
            ("vendor/demo/views/old.html", ""),
            ("vendor/demo/views/new.html", ""),
        ],
    );
    let snapshot = r.path().join("graph.json");
    let old = laravel_brain::store::rescan(r.path(), &snapshot).unwrap();
    assert!(edge(&old, "home", "old"));
    fs::write(
        r.path().join("vendor/demo/views/home.html"),
        r#"{% include "new" %}"#,
    )
    .unwrap();
    let next = laravel_brain::store::rescan(r.path(), &snapshot).unwrap();
    assert!(edge(&next, "home", "new"));
    assert!(!edge(&next, "home", "old"));
}
