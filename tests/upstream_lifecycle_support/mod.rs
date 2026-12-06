#![allow(dead_code)]
use laravel_brain::{
    graph::{Node, Scan},
    scan,
};
use serde_json::Value;
use std::{fs, path::Path};
pub fn project(source: &str) -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    write(
        t.path(),
        "Cargo.toml",
        "[package]\nname='lifecycle-upstream'\nversion='0.1.0'\nedition='2024'\n[dependencies]\nlaravel-rust='=0.2.0'\n",
    );
    write(t.path(), "src/lib.rs", source);
    t
}
pub fn write(root: &Path, path: &str, source: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, source).unwrap();
}
pub fn config(root: &Path, extra: &str) {
    let p = root.join("Cargo.toml");
    let mut s = fs::read_to_string(&p).unwrap();
    s.push_str(extra);
    fs::write(p, s).unwrap();
}
pub fn run(source: &str) -> Scan {
    scan(project(source).path()).unwrap()
}
pub fn node<'a>(s: &'a Scan, id: &str) -> &'a Node {
    s.graph
        .nodes
        .iter()
        .find(|n| n.id == id)
        .unwrap_or_else(|| {
            panic!(
                "Missing {id}; {:?}",
                s.graph.nodes.iter().map(|n| &n.id).collect::<Vec<_>>()
            )
        })
}
pub fn edge(s: &Scan, from: &str, to: &str) -> bool {
    s.graph
        .edges
        .iter()
        .any(|e| e.source == from && e.target == to)
}
pub fn values(s: &Scan, kind: &str) -> Vec<Value> {
    s.graph
        .nodes
        .iter()
        .filter(|n| n.kind == kind)
        .map(|n| n.data.clone())
        .collect()
}
