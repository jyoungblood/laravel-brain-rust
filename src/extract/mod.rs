pub mod graph;
pub(crate) mod source;
use crate::Result;
use std::{fs, path::Path};

pub fn read(root: &Path) -> Result<(source::Source, graph::Graph)> {
    let manifest: toml::Value = toml::from_str(&fs::read_to_string(root.join("Cargo.toml"))?)?;
    let package = manifest
        .get("package")
        .and_then(|p| p.get("name"))
        .and_then(|n| n.as_str())
        .ok_or("Select a Cargo package directory, not a virtual workspace root")?;
    let library = manifest.get("lib");
    let has_lib = library.is_some()
        || (manifest["package"].get("autolib").and_then(|v| v.as_bool()) != Some(false)
            && root.join("src/lib.rs").is_file());
    let mut binaries = std::collections::BTreeSet::new();
    if manifest["package"]
        .get("autobins")
        .and_then(|v| v.as_bool())
        != Some(false)
    {
        if root.join("src/main.rs").is_file() {
            binaries.insert("src/main.rs".to_owned());
        }
        if root.join("src/bin").is_dir() {
            for entry in fs::read_dir(root.join("src/bin"))? {
                let entry = entry?;
                let path = entry.path();
                let candidate = if path.is_dir() {
                    path.join("main.rs")
                } else {
                    path
                };
                if candidate.is_file() && candidate.extension().is_some_and(|e| e == "rs") {
                    binaries.insert(candidate.strip_prefix(root)?.to_string_lossy().into_owned());
                }
            }
        }
    }
    let mut explicit = vec![];
    if let Some(bins) = manifest.get("bin").and_then(|v| v.as_array()) {
        for bin in bins {
            let name = bin.get("name").and_then(|v| v.as_str()).unwrap_or(package);
            let path = if let Some(path) = bin.get("path").and_then(|v| v.as_str()) {
                path.to_owned()
            } else if name == package && root.join("src/main.rs").is_file() {
                "src/main.rs".to_owned()
            } else if root.join(format!("src/bin/{name}.rs")).is_file() {
                format!("src/bin/{name}.rs")
            } else {
                format!("src/bin/{name}/main.rs")
            };
            binaries.insert(path.clone());
            explicit.push(path);
        }
    }
    let entry = if has_lib {
        library
            .and_then(|v| v.get("path"))
            .and_then(|v| v.as_str())
            .unwrap_or("src/lib.rs")
            .to_owned()
    } else {
        explicit
            .first()
            .cloned()
            .or_else(|| binaries.get("src/main.rs").cloned())
            .or_else(|| binaries.first().cloned())
            .ok_or("No Cargo library or binary source target found")?
    };
    let name = library
        .and_then(|v| v.get("name"))
        .and_then(|v| v.as_str())
        .unwrap_or(package)
        .replace('-', "_");
    let mut graph = graph::Graph {
        nodes: vec![],
        edges: vec![],
        notices: vec![],
    };
    let omitted: Vec<_> = binaries.into_iter().filter(|path| path != &entry).collect();
    if !omitted.is_empty() {
        graph.notice("unscanned_cargo_targets", &entry,
            &format!("This scan follows {entry} and its modules. Separate binary targets are not included: {}. A package scan is not a merged workspace/binary graph.", omitted.join(", ")),
            None);
    }
    let source = source::Source::read(root, &entry, &name, &mut graph)?;
    source.add_models(&mut graph);
    source.add_source_routes(&mut graph);
    graph.normalize();
    Ok((source, graph))
}
