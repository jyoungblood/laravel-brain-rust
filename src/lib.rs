//! Source-only Rust port of Laravel Brain. The target application is never built or run.
//!
//! Use [`scan`] for an in-memory graph, or [`store::rescan`] to reuse analysis and
//! publish a snapshot. [`api::router`] serves that snapshot and the bundled viewer.
//! [`mcp`] exposes the same persisted data to MCP clients. The optional `laravel`
//! feature supplies a native service provider; `database` enables explicit
//! database metadata inspection through [`catalogue`].
//!
//! ```no_run
//! use std::path::Path;
//!
//! let scan = laravel_brain::scan(Path::new("/path/to/rust-package"))?;
//! for node in &scan.graph.nodes {
//!     println!("{}: {}", node.kind, node.label);
//! }
//! # Ok::<(), Box<dyn std::error::Error + Send + Sync>>(())
//! ```
//!
//! Graph payloads retain Laravel Brain's JSON schema for viewer compatibility.
//! Consult [`graph::Scan::diagnostics`] and [`graph::Scan::capabilities`] before
//! interpreting absent edges: source analysis cannot prove runtime behavior.
#[cfg(all(
    any(feature = "laravel", feature = "laravel-0-3", feature = "laravel-0-4"),
    not(debug_assertions)
))]
compile_error!(
    "native Brain integration is development-only; disable the application's Brain feature for release builds. Install the standalone CLI without the laravel feature."
);

pub mod api;
pub mod catalogue;
pub mod external_security;
mod extract;
pub mod graph;
pub mod history;
pub mod incremental;
pub mod intelligence;
#[cfg(any(feature = "laravel", feature = "laravel-0-3", feature = "laravel-0-4"))]
pub mod laravel;
pub mod mcp;
pub mod store;
/// Errors from source parsing, filesystem access, and optional integrations.
pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};
/// Laravel Brain revision used for the viewer and behavior compatibility tests.
pub const UPSTREAM: &str = "07df09a40269db5bdac7ec242141bb825eae4e51";
/// Produce a stable, shortened SHA-256 identifier for graph entities.
pub fn digest(s: &str) -> String {
    format!("{:x}", Sha256::digest(s.as_bytes()))[..20].into()
}
/// Analyze one Cargo package without executing its source, build script, or macros.
///
/// `project` must contain a package manifest; virtual workspace roots are rejected.
/// This performs a full scan and does not write a snapshot. Source files, configured
/// external reports, and available Git history are read from the project.
///
/// # Errors
///
/// Returns an error when required input cannot be read or parsed, an external
/// report is invalid, or the resulting graph violates its structural invariants.
pub fn scan(project: &Path) -> Result<graph::Scan> {
    scan_cached(project, None)
}
pub(crate) fn scan_cached(
    project: &Path,
    previous: Option<&incremental::AnalysisCache>,
) -> Result<graph::Scan> {
    // syn and AST visitors use recursive descent. A bounded source depth plus a
    // dedicated stack keeps ordinary generated modules safe in CLI and server use.
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("laravel-brain-analysis".into())
            .stack_size(64 * 1024 * 1024)
            .spawn_scoped(scope, || scan_inner(project, previous))?
            .join()
            .map_err(|_| "Source analysis thread panicked")?
    })
}
fn scan_inner(
    project: &Path,
    previous: Option<&incremental::AnalysisCache>,
) -> Result<graph::Scan> {
    let project = project.canonicalize()?;
    let manifest: toml::Value = toml::from_str(&fs::read_to_string(project.join("Cargo.toml"))?)?;
    let name = manifest
        .get("package")
        .and_then(|p| p.get("name"))
        .and_then(|n| n.as_str())
        .ok_or("Select a Cargo package directory, not a virtual workspace root")?;
    let at =
        time::OffsetDateTime::now_utc().format(&time::format_description::well_known::Rfc3339)?;
    let (source, raw) = extract::read(&project)?;
    let (mut graph, mut diagnostics, analysis_cache) = source.brain(&raw, name, &at, previous);
    source.decorate_inventory(&mut graph);
    diagnostics.push(json!({"code":"source_analysis_scope","subject":"project","message":"Source declarations only. Conditional compilation, arbitrary procedural macro expansion, generated code and runtime registration are not evaluated. Supported syntax macros are interpreted; trait edges are possible source implementations, not proven runtime dispatch. Missing edges do not prove no impact."}));
    graph.meta["packages"] = packages(&manifest, project.join("package.json").as_path());
    graph.meta["root"] = json!(project);
    graph.meta["runtime"] = json!("rust");
    graph.meta["parsedSourceFiles"] = json!(source.parsed_file_count());
    graph.meta["upstream"] = json!(UPSTREAM);
    for report in external_security::configured(&manifest)? {
        let value: Value = serde_json::from_slice(&external_security::read(&project, report)?)?;
        let count = external_security::apply(&project, &mut graph, &value, report)?;
        diagnostics.push(json!({"code":"external_security_report","subject":report,"findingCount":count,"message":"Imported explicit report; freshness and coverage depend on its producer. No external scanner or target code was executed."}));
    }
    let settings = manifest
        .get("package")
        .and_then(|p| p.get("metadata"))
        .and_then(|m| m.get("laravel-brain"));
    let churn_enabled = settings
        .and_then(|m| m.get("churn"))
        .and_then(|v| v.get("enabled"))
        .and_then(toml::Value::as_bool)
        .unwrap_or(true);
    if churn_enabled {
        history::annotate(&project, &mut graph);
    }
    graph.normalize();
    graph.validate()?;
    let mut tabs = BTreeMap::new();
    let mut entries = vec![];
    for node in &graph.nodes {
        let category = match node.kind.as_str() {
            "route" => "Route",
            "command" => "Command",
            "channel" => "Channel",
            "schedule" => "Schedule",
            _ => continue,
        };
        let id = format!("{}-{}", category.to_lowercase(), digest(&node.id));
        let mut ids = graph.reachable(std::slice::from_ref(&node.id), usize::MAX);
        // Shared owner cards accompany methods without pulling sibling methods into route tabs.
        for e in &graph.edges {
            if e.kind == "controller-to-action" && ids.contains(&e.target) {
                ids.insert(e.source.clone());
            }
        }
        if category == "Channel" {
            for edge in &graph.edges {
                if edge.target == node.id && edge.kind == "event-to-channel" {
                    ids.insert(edge.source.clone());
                }
            }
        }
        let mut sub = graph.subset(&ids);
        sub.edges.retain(|e| e.kind != "model-relationship");
        if category == "Route" {
            let entry = sub
                .edges
                .iter()
                .find(|e| e.source == node.id && e.kind == "route-to-action")
                .cloned();
            if let Some(entry) = entry
                && let Some(controller) = sub
                    .edges
                    .iter()
                    .find(|e| e.target == entry.target && e.kind == "controller-to-action")
                    .map(|e| e.source.clone())
            {
                sub.edges.retain(|e| e.id != entry.id);
                sub.edge(&node.id, &controller, "calls", "route-to-controller");
            }
        }
        sub.normalize();
        let label = if category == "Command" {
            node.data["signature"].as_str().unwrap_or(&node.label)
        } else {
            &node.label
        };
        let mut entry = json!({"id":id,"label":label,"routeCount":if category=="Route"{1}else{0},"nodeCount":sub.nodes.len(),"edgeCount":sub.edges.len(),"file":format!(".graph-{id}.json"),"routeFile":node.data["file"],"category":category,"schedule":node.data["schedule"]});
        entry
            .as_object_mut()
            .unwrap()
            .extend(sub.issue_manifest_fields().as_object().unwrap().clone());
        entries.push(entry);
        tabs.insert(id, sub);
    }
    for (id, label, category, kinds) in [
        ("erd--models", "Model ERD", "ERD", vec!["model"]),
        (
            "events--choreography",
            "Events",
            "Events",
            vec!["event", "listener"],
        ),
        ("architecture--all", "Architecture", "Architecture", vec![]),
    ] {
        let ids = graph
            .nodes
            .iter()
            .filter(|n| kinds.is_empty() || kinds.contains(&n.kind.as_str()))
            .map(|n| n.id.clone())
            .collect();
        let mut sub = graph.subset(&ids);
        if category == "ERD" {
            sub = graph.model_erd();
        }
        if sub.nodes.is_empty() {
            continue;
        }
        entries.push(json!({"id":id,"label":label,"category":category,"routeCount":0,"nodeCount":sub.nodes.len(),"edgeCount":sub.edges.len(),"file":format!(".graph-{id}.json")}));
        tabs.insert(id.into(), sub);
    }
    let reachability_enabled = settings
        .and_then(|m| m.get("reachability"))
        .and_then(|v| v.get("enabled"))
        .and_then(toml::Value::as_bool)
        .unwrap_or(true);
    if reachability_enabled {
        let report = graph::reachability::Report::from_graph(&graph, &diagnostics);
        if let Some(reach) = report.tab(name, &at) {
            entries.push(json!({"id":"reachability--inventory","label":"Reachability","category":"Reachability","routeCount":report.unreached.len(),"nodeCount":reach.nodes.len(),"edgeCount":reach.edges.len(),"file":".graph-reachability--inventory.json"}));
            tabs.insert("reachability--inventory".into(), reach);
        }
        graph.meta["reachability"] = serde_json::to_value(report)?;
    }
    entries.sort_by_key(|e| format!("{}{}", e["category"], e["label"]));
    let mut manifest = json!({"project":name,"analyzedAt":at,"totalRoutes":graph.nodes.iter().filter(|n|n.kind=="route").count(),"totalNodes":graph.nodes.len(),"totalEdges":graph.edges.len(),"tabs":entries,"riskiestFiles":history::riskiest(&graph)});
    if !churn_enabled {
        manifest.as_object_mut().unwrap().remove("riskiestFiles");
    }
    manifest["analysis"] = analysis_cache.summary();
    let capabilities = json!({"runtime":"rust","mode":"source-only","upstream":UPSTREAM,"scanExecutesTarget":false,"sourceCoverage":"partial","fullFeatureParity":false,"routes":true,"callChains":true,"models":true,"flow":true,"liveDatabase":false,"arbitraryMacroExpansion":false,"syntaxMacroArguments":true,"boundedDeclarativeMacros":true,"dynamicDispatch":"source-candidates","securityAnalysis":"bounded-source-dataflow","externalSecurityReports":["SARIF","Semgrep","cargo-audit","findings"],"securityRules":["PUBLIC_WRITE","MISSING_THROTTLE","MASS_ASSIGNMENT","UNVALIDATED_INPUT","XSS_DIRECT_OUTPUT","XSS_HTML_DECODE","XSS_TEMPLATE_UNESCAPED","SQL_INJECTION","OPEN_REDIRECT","SSRF"],"filament":"PHP-specific; no Rust adapter","livewire":"PHP-specific; no Rust adapter"});
    let mut sources = BTreeMap::new();
    for node in &graph.nodes {
        if let Some(file) = node.data["file"].as_str()
            && !sources.contains_key(file)
            && let Ok(path) = intelligence::source_path(&project, file)
        {
            sources.insert(file.to_owned(), fs::read_to_string(path)?);
        }
    }
    Ok(graph::Scan {
        analysis_cache: Some(analysis_cache),
        manifest,
        graph,
        tabs,
        diagnostics,
        capabilities,
        sources,
    })
}
fn packages(cargo: &toml::Value, frontend: &Path) -> Value {
    let mut out = vec![];
    for (group, dev) in [("dependencies", false), ("dev-dependencies", true)] {
        if let Some(deps) = cargo.get(group).and_then(|v| v.as_table()) {
            for (name, value) in deps {
                out.push(json!({"name":name,"version":value.as_str().or_else(||value.get("version").and_then(|v|v.as_str())).unwrap_or("path/git/workspace"),"dev":dev,"ecosystem":"cargo"}));
            }
        }
    }
    if let Ok(text) = fs::read_to_string(frontend)
        && let Ok(value) = serde_json::from_str::<Value>(&text)
    {
        for (group, dev) in [("dependencies", false), ("devDependencies", true)] {
            if let Some(deps) = value[group].as_object() {
                for (name, version) in deps {
                    out.push(json!({"name":name,"version":version,"dev":dev,"ecosystem":"npm"}));
                }
            }
        }
    }
    json!(out)
}
/// Fingerprint source files only. Watch mode never runs Cargo or the target executable.
pub fn fingerprint(root: &Path) -> Result<String> {
    Ok(format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&source_fingerprints(root)?)?)
    ))
}
pub(crate) fn source_fingerprints(root: &Path) -> Result<BTreeMap<String, String>> {
    fn walk(
        path: &Path,
        root: &Path,
        seen: &mut BTreeSet<std::path::PathBuf>,
        files: &mut BTreeMap<String, String>,
    ) -> Result<()> {
        let real = path.canonicalize()?;
        if !real.starts_with(root) || !seen.insert(real.clone()) {
            return Ok(());
        }
        if real.is_dir() {
            let mut entries: Vec<_> = fs::read_dir(real)?.collect::<std::result::Result<_, _>>()?;
            entries.sort_by_key(|e| e.file_name());
            for e in entries {
                if ["target", "node_modules", ".git", ".brain"]
                    .iter()
                    .any(|n| e.file_name() == *n)
                    || (e.file_name() == "vendor" && path == root)
                {
                    continue;
                }
                walk(&e.path(), root, seen, files)?;
            }
        } else if real.extension().is_some_and(|e| e == "rs" || e == "html")
            || (real
                .strip_prefix(root)
                .is_ok_and(|p| p.starts_with("resources"))
                && real.extension().is_some_and(|e| {
                    ["tsx", "ts", "jsx", "js", "vue", "svelte", "html"]
                        .iter()
                        .any(|ext| e == *ext)
                }))
            || real
                .file_name()
                .is_some_and(|n| n == "Cargo.toml" || n == "Cargo.lock" || n == "package.json")
        {
            files.insert(
                real.strip_prefix(root)?.to_string_lossy().into_owned(),
                format!("{:x}", Sha256::digest(fs::read(real)?)),
            );
        }
        Ok(())
    }
    let root = root.canonicalize()?;
    let mut files = BTreeMap::new();
    walk(&root, &root, &mut BTreeSet::new(), &mut files)?;
    // Explicit local Cargo dependencies can be kept below vendor/, which the
    // broad project walk skips. Hash only those registered packages there.
    for package in graph::source_paths::cargo_packages(&root) {
        if package.directory.starts_with(root.join("vendor")) {
            walk(&package.directory, &root, &mut BTreeSet::new(), &mut files)?;
        }
    }
    // A source-declared namespace can point at a vendored template directory.
    // Hash literal paths without parsing ASTs in this lightweight pre-scan pass.
    let mut template_roots = BTreeSet::new();
    for file in files.keys().filter(|f| f.ends_with(".rs")) {
        let Ok(source) = fs::read_to_string(root.join(file)) else {
            continue;
        };
        for directory in graph::source_paths::literal_view_directories(&source) {
            if directory.starts_with("vendor/")
                && let Ok(path) = root.join(&directory).canonicalize()
                && path.starts_with(&root)
                && path.is_dir()
            {
                template_roots.insert(path);
            }
        }
    }
    let manifest: toml::Value = toml::from_str(&fs::read_to_string(root.join("Cargo.toml"))?)?;
    if let Some(patterns) = manifest
        .get("package")
        .and_then(|v| v.get("metadata"))
        .and_then(|v| v.get("laravel-brain"))
        .and_then(|v| v.get("view-paths"))
        .and_then(toml::Value::as_array)
    {
        for pattern in patterns.iter().filter_map(toml::Value::as_str) {
            for path in graph::source_paths::glob_directories(&root.join(pattern)) {
                if let Ok(path) = path.canonicalize()
                    && path.starts_with(root.join("vendor"))
                {
                    template_roots.insert(path);
                }
            }
        }
    }
    for path in template_roots {
        walk(&path, &root, &mut BTreeSet::new(), &mut files)?;
    }

    for report in external_security::configured(&manifest)? {
        files.insert(
            format!("@report:{report}"),
            format!(
                "{:x}",
                Sha256::digest(external_security::read(&root, report)?)
            ),
        );
    }
    Ok(files)
}
