//! Source lookup, focused architecture context, usages, and agent-rule generation.
//! Filesystem reads are confined to the selected project; rule generation requires
//! an explicit call and preserves existing files unless replacement is requested.
use crate::{
    Result,
    graph::{Graph, Scan},
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Component, Path, PathBuf},
};
pub fn source_path(root: &Path, path: &str) -> Result<PathBuf> {
    let root = root.canonicalize()?;
    let path = Path::new(path);
    let real = if path.is_absolute() {
        path.to_owned()
    } else {
        root.join(path)
    }
    .canonicalize()?;
    let rust = real.extension().is_some_and(|e| e == "rs");
    let template = real.extension().is_some_and(|e| e == "html")
        || real
            .strip_prefix(&root)
            .is_ok_and(|p| p.starts_with("resources"))
            && real.extension().is_some_and(|e| {
                ["tsx", "ts", "jsx", "js", "vue", "svelte", "html"]
                    .iter()
                    .any(|ext| e == *ext)
            });
    if !real.starts_with(&root) || !(rust || template) || !real.is_file() {
        return Err(
            "Source must be Rust code or a resources template inside the selected project".into(),
        );
    }
    Ok(real)
}
pub fn usages(graph: &Graph, id: &str) -> Result<Value> {
    let Some(node) = graph.nodes.iter().find(|n| n.id == id) else {
        return Ok(Value::Null);
    };
    let mut files: BTreeMap<(Option<String>, String), Vec<Value>> = BTreeMap::new();
    let mut callers: BTreeMap<&str, Vec<&crate::graph::Edge>> = BTreeMap::new();
    for edge in graph
        .edges
        .iter()
        .filter(|e| e.target == id && e.source != id)
    {
        callers.entry(&edge.source).or_default().push(edge);
    }
    for (source, edges) in callers {
        if let Some(caller) = graph.nodes.iter().find(|n| n.id == source) {
            let join = |kind: bool| {
                let mut values = Vec::new();
                for edge in &edges {
                    let value = if kind { &edge.kind } else { &edge.label };
                    if !value.is_empty() && !values.contains(&value.as_str()) {
                        values.push(value.as_str());
                    }
                }
                values.join(", ")
            };
            let file = caller.data["file"]
                .as_str()
                .filter(|f| !f.is_empty())
                .map(str::to_owned);
            let identity = if file.is_none() {
                caller.id.clone()
            } else {
                String::new()
            };
            files.entry((file,identity)).or_default().push(json!({"nodeId":caller.id,"label":caller.label,"type":caller.kind,"edgeLabel":join(false),"edgeType":join(true)}));
        }
    }
    let count: usize = files.values().map(Vec::len).sum();
    let file_count = files.keys().filter(|(file, _)| file.is_some()).count();
    Ok(
        json!({"nodeId":id,"label":node.label,"type":node.kind,"file":node.data["file"],"usageCount":count,"fileCount":file_count,"files":files.into_iter().map(|((file,_),usages)|json!({"file":file,"count":usages.len(),"usages":usages})).collect::<Vec<_>>()}),
    )
}
pub fn context(
    scan: &Scan,
    root: &Path,
    node: Option<&str>,
    route: Option<&str>,
    budget: usize,
) -> Result<Value> {
    let graph = &scan.graph;
    let focal = if let Some(id) = node {
        Some(
            graph
                .nodes
                .iter()
                .find(|n| n.id == id)
                .ok_or("Node not found")?,
        )
    } else if let Some(label) = route {
        Some(
            graph
                .nodes
                .iter()
                .find(|n| {
                    n.kind == "route"
                        && (n.label.eq_ignore_ascii_case(label)
                            || ["uri", "name"].iter().any(|key| {
                                n.data[key]
                                    .as_str()
                                    .is_some_and(|v| v.eq_ignore_ascii_case(label))
                            }))
                })
                .ok_or("Route not found")?,
        )
    } else {
        None
    };
    let selected = if let Some(n) = focal {
        graph.subset(&graph.reachable(std::slice::from_ref(&n.id), 3))
    } else {
        graph.clone()
    };
    let mut markdown = format!(
        "# {} — Rust architecture\n\nSource-only scan. Missing edges are not proof of no impact.\n\n",
        scan.manifest["project"].as_str().unwrap_or("Project")
    );
    markdown.push_str("## Analysis notes\n\n");
    for note in &scan.diagnostics {
        markdown.push_str(&format!(
            "- {}: {}\n",
            note["subject"]
                .as_str()
                .or_else(|| note["code"].as_str())
                .unwrap_or("project"),
            note["message"]
                .as_str()
                .unwrap_or("Unresolved source analysis")
        ));
    }
    markdown.push('\n');
    markdown.push_str("## Symbols\n\n");
    for n in &selected.nodes {
        markdown.push_str(&format!("- {}: {} (`{}`)\n", n.kind, n.label, n.id));
    }
    markdown.push_str("\n## Call chain\n\n");
    for e in &selected.edges {
        markdown.push_str(&format!(
            "- `{}` → `{}` ({})\n",
            e.source, e.target, e.label
        ));
    }
    markdown.push_str("\n## Complexity and operations\n\n");
    for n in &selected.nodes {
        if n.data.get("metrics").is_some() {
            markdown.push_str(&format!(
                "- {}: complexity {}, {} lines; queries {}; cache {}; HTTP {}\n",
                n.label,
                n.data["metrics"]["cyclomaticComplexity"],
                n.data["metrics"]["lineCount"],
                n.data["dbQueries"],
                n.data["cacheOps"],
                n.data["httpCalls"]
            ));
        }
    }
    let mut cache_operations = Vec::new();
    for node in &selected.nodes {
        for op in node.data["cacheOps"].as_array().into_iter().flatten() {
            let mut detail = String::new();
            let tags = op["tags"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>();
            if !tags.is_empty() {
                detail.push_str(&format!(" tags={}", tags.join(",")));
            }
            if let Some(store) = op["store"].as_str().filter(|s| !s.is_empty()) {
                detail.push_str(&format!(" store={store}"));
            }
            if let Some(ttl) = op["ttl"].as_i64() {
                detail.push_str(&format!(" ttl={ttl}s"));
            }
            let key = if op["keyKind"] == "none" {
                String::new()
            } else if op["keyKind"] == "computed" {
                " (computed key)".into()
            } else {
                format!(" \"{}\"", op["key"].as_str().unwrap_or(""))
            };
            cache_operations.push(format!(
                "- {} {}{}{} (in {})",
                op["kind"].as_str().unwrap_or("unknown"),
                op["method"].as_str().unwrap_or("?"),
                key,
                detail,
                node.label
            ));
        }
    }
    if !cache_operations.is_empty() {
        markdown.push_str(&format!(
            "\n## Cache Operations\n\n{}\n",
            cache_operations.join("\n")
        ));
    }
    let structural_chars = markdown.len();
    let max_chars = budget.clamp(500, 50_000) * 4;
    // Match upstream's priority: structural facts, a bounded dependency share,
    // then focal source first. Neither package ecosystem may silently disappear.
    let package_budget = max_chars.saturating_sub(structural_chars) / 4;
    markdown.push_str(&package_context(&graph.meta["packages"], package_budget));
    markdown.push_str("\n## Source snippets\n\n");
    let mut nodes: Vec<_> = selected.nodes.iter().collect();
    if let Some(f) = focal {
        nodes.sort_by_key(|n| if n.id == f.id { 0 } else { 1 });
    }
    let mut emitted = BTreeSet::new();
    for n in nodes {
        let Some(file) = n.data["file"].as_str() else {
            continue;
        };
        let source = Path::new(file);
        if source
            .components()
            .any(|c| matches!(c, Component::ParentDir))
            || (source.is_absolute()
                && !root
                    .canonicalize()
                    .is_ok_and(|root| source.starts_with(root)))
        {
            continue;
        }
        let Some(content) = scan.sources.get(file) else {
            continue;
        };
        if !emitted.insert(file) {
            continue;
        }
        // A Rust focal node is often a function near the end of a large module,
        // whereas upstream's PHP focal class commonly occupies the whole file.
        // Preserve that function's body before spending space on other code.
        let (source, range) = if focal.is_some_and(|f| f.id == n.id)
            && let (Some(start), Some(end)) =
                (n.data["startLine"].as_u64(), n.data["endLine"].as_u64())
        {
            (
                content
                    .lines()
                    .skip(start.saturating_sub(1) as usize)
                    .take(end.saturating_sub(start) as usize + 1)
                    .collect::<Vec<_>>()
                    .join("\n"),
                format!(" (focal excerpt, lines {start}–{end})"),
            )
        } else {
            (content.clone(), String::new())
        };
        let content = &source;
        let heading = format!("### {file}{range}\n\n```rust\n");
        let closing = "\n```\n\n";
        let marker = "\n// … source truncated to fit budget";
        let remaining = max_chars.saturating_sub(markdown.len() + heading.len() + closing.len());
        if remaining == 0 {
            break;
        }
        let snippet = if content.len() <= remaining {
            content.clone()
        } else {
            if remaining <= marker.len() {
                break;
            }
            let mut end = remaining - marker.len();
            while !content.is_char_boundary(end) {
                end -= 1;
            }
            format!("{}{marker}", &content[..end])
        };
        markdown.push_str(&format!("{heading}{snippet}{closing}"));
    }
    Ok(
        json!({"project":scan.manifest["project"],"nodeId":focal.map(|n|&n.id),"nodes":selected.nodes,"edges":selected.edges,"packages":graph.meta["packages"],"markdown":markdown,"budget":budget,"structuralBudgetExceeded":structural_chars>max_chars,"diagnostics":scan.diagnostics,"capabilities":scan.capabilities}),
    )
}
fn package_context(packages: &Value, budget: usize) -> String {
    let mut out = String::new();
    for (ecosystem, title) in [
        ("cargo", "Backend Packages (Cargo.toml)"),
        ("npm", "Frontend Packages (package.json)"),
    ] {
        let rows: Vec<_> = packages
            .as_array()
            .into_iter()
            .flatten()
            .filter(|p| p["ecosystem"] == ecosystem)
            .collect();
        if rows.is_empty() {
            continue;
        }
        let heading = format!("\n## {title}\n\n");
        let omission = |n| format!("… {n} packages omitted\n");
        let mut table = heading;
        let mut used = 0;
        for row in &rows {
            let line = format!(
                "- {}: {}\n",
                row["name"].as_str().unwrap_or("?"),
                row["version"].as_str().unwrap_or("?")
            );
            if table.len() + line.len() + omission(rows.len() - used).len() > budget / 2 {
                break;
            }
            table.push_str(&line);
            used += 1;
        }
        if used < rows.len() {
            table.push_str(&omission(rows.len() - used));
        }
        out.push_str(&table);
    }
    out
}
pub const TARGETS: &[(&str, &str, &str)] = &[
    ("claude", "CLAUDE.md", "Claude"),
    ("cursor", ".cursor/rules/laravel-brain.mdc", "Cursor"),
    ("windsurf", ".windsurf/rules/laravel-brain.md", "Windsurf"),
    (
        "copilot",
        ".github/copilot-instructions.md",
        "GitHub Copilot",
    ),
    ("junie", ".junie/guidelines.md", "Junie"),
    ("aider", "CONVENTIONS.md", "Aider"),
    ("agents", "AGENTS.md", "Agents"),
    ("codex", "CODEX.md", "Codex"),
];
pub fn rules(scan: &Scan, target: &str) -> Result<String> {
    if !TARGETS.iter().any(|(t, _, _)| *t == target) {
        return Err(format!("Unknown target: {target}").into());
    }
    let mut output = if target == "cursor" {
        "---\ndescription: Rust project architecture from Brain\nalwaysApply: true\n---\n\n"
            .to_owned()
    } else {
        String::new()
    };
    output.push_str(&format!("# {} — architecture guide\n\nGenerated by Laravel Brain from source declarations. Re-scan after changes.\n\nRuntime: Rust. {} routes, {} nodes, {} edges.\n\nUse Cargo for formatting, checking and tests. Inspect source before changing behavior. Dynamic dispatch and generated code may not appear in this graph.\n\n## Routes\n\n",scan.manifest["project"].as_str().unwrap_or("Project"),scan.manifest["totalRoutes"],scan.manifest["totalNodes"],scan.manifest["totalEdges"]));
    for n in scan.graph.nodes.iter().filter(|n| n.kind == "route") {
        output.push_str(&format!("- {} → {}\n", n.label, n.data["handler"]));
    }
    output.push_str("\n## Complexity hotspots\n\n");
    let mut nodes: Vec<_> = scan
        .graph
        .nodes
        .iter()
        .filter(|n| n.data["fatMethod"] == true)
        .collect();
    nodes.sort_by_key(|n| {
        std::cmp::Reverse(
            n.data["metrics"]["cyclomaticComplexity"]
                .as_u64()
                .unwrap_or(0),
        )
    });
    for n in nodes.iter().take(20) {
        output.push_str(&format!(
            "- {}: complexity {}, {}\n",
            n.label, n.data["metrics"]["cyclomaticComplexity"], n.data["file"]
        ));
    }
    output.push_str(&format!(
        "\n## Packages\n\n```json\n{}\n```\n",
        serde_json::to_string_pretty(&scan.graph.meta["packages"])?
    ));
    Ok(output)
}
fn safe_destination(root: &Path, relative: &str) -> Result<PathBuf> {
    if Path::new(relative)
        .components()
        .any(|p| !matches!(p, Component::Normal(_)))
    {
        return Err("Invalid rules path".into());
    }
    let root = root.canonicalize()?;
    let dest = root.join(relative);
    let mut cursor = root.clone();
    for component in Path::new(relative).components() {
        cursor.push(component);
        if fs::symlink_metadata(&cursor).is_ok_and(|m| m.file_type().is_symlink()) {
            return Err("Rules paths may not traverse symlinks".into());
        }
    }
    let mut ancestor = dest.as_path();
    while !ancestor.exists() {
        ancestor = ancestor.parent().ok_or("Invalid destination")?;
    }
    if !ancestor.canonicalize()?.starts_with(&root) {
        return Err("Rules destination escapes project through a symlink".into());
    }
    Ok(dest)
}
pub fn generate_rules(
    scan: &Scan,
    root: &Path,
    targets: &[String],
    force: bool,
    dry_run: bool,
) -> Result<(u16, Value)> {
    let targets = if targets.is_empty() {
        TARGETS.iter().map(|(t, _, _)| t.to_string()).collect()
    } else {
        targets.to_vec()
    };
    let mut prepared = vec![];
    for target in targets {
        let (_, path, label) = TARGETS
            .iter()
            .find(|(t, _, _)| *t == target)
            .ok_or("Unknown rules target")?;
        let dest = safe_destination(root, path)?;
        prepared.push((target, path, label, dest));
    }
    let existing: Vec<_> = prepared
        .iter()
        .filter(|(_, _, _, p)| p.exists())
        .map(|(target, path, label, _)| json!({"target":target,"path":path,"label":label}))
        .collect();
    if !force && !existing.is_empty() && !dry_run {
        return Ok((
            409,
            json!({"existing":existing,"message":"Files already exist. Set force=true to overwrite."}),
        ));
    }
    let mut results = vec![];
    for (target, path, label, dest) in prepared {
        let content = rules(scan, &target)?;
        if !dry_run {
            fs::create_dir_all(dest.parent().unwrap())?;
            let dest = safe_destination(root, path)?;
            fs::write(dest, content)?;
        }
        results.push(
            json!({"target":target,"path":path,"label":label,"success":true,"dryRun":dry_run}),
        );
    }
    Ok((200, json!({"results":results})))
}
