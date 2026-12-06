//! Disposable, content-addressed analysis facts. Publication remains a single atomic snapshot.
use crate::graph::{Edge, Graph, Node};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct AnalysisCache {
    pub engine: String,
    pub environment: String,
    pub input_fingerprint: String,
    pub files: BTreeMap<String, String>,
    pub functions: BTreeMap<String, FunctionFacts>,
    pub analyzed: usize,
    pub reused: usize,
    pub reason: String,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct FunctionFacts {
    pub file_hash: String,
    pub data: Value,
    pub trace: TraceFacts,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct TraceFacts {
    #[serde(default)]
    pub flow_effects: Vec<FlowEffect>,
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    pub diagnostics: Vec<Value>,
    pub queries: Vec<Value>,
    pub cache: Vec<Value>,
    pub http: Vec<Value>,
    pub n1: bool,
    pub regions: BTreeMap<String, (String, Vec<String>)>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FlowEffect {
    pub start: (usize, usize),
    pub end: (usize, usize),
    pub kind: String,
    pub data: Value,
}
fn annotate_flow(steps: &mut Value, effect: &FlowEffect) -> bool {
    let mut matched = false;
    for step in steps.as_array_mut().into_iter().flatten() {
        let mut child = false;
        for branch in ["then", "else", "body"] {
            if let Some(steps) = step.get_mut(branch) {
                child |= annotate_flow(steps, effect);
            }
        }
        let span = &step["_span"];
        let start = (
            span[0].as_u64().unwrap_or(u64::MAX) as usize,
            span[1].as_u64().unwrap_or(0) as usize,
        );
        let end = (
            span[2].as_u64().unwrap_or(0) as usize,
            span[3].as_u64().unwrap_or(0) as usize,
        );
        let contains = start <= effect.start && end >= effect.end;
        if contains
            && effect.kind == "query"
            && effect.data["n1"] == true
            && (!child || step["type"] == "loop")
        {
            step["n1"] = json!(true);
        }
        if contains && !child && effect.kind == "http" {
            if !step["http"].is_array() {
                step["http"] = json!([]);
            }
            let calls = step["http"].as_array_mut().unwrap();
            if !calls.contains(&effect.data) {
                calls.push(effect.data.clone());
            }
        }
        if contains && !child && effect.kind == "cache" && step.get("cache").is_none() {
            step["cache"] = effect.data.clone();
            if step["type"] == "call" || step["type"] == "assign" {
                step["type"] = json!("cache");
            }
        }
        matched |= contains || child;
    }
    matched
}
fn clean_flow(steps: &mut Value) {
    for step in steps.as_array_mut().into_iter().flatten() {
        if let Some(object) = step.as_object_mut() {
            object.remove("_span");
        }
        for branch in ["then", "else", "body"] {
            if let Some(steps) = step.get_mut(branch) {
                clean_flow(steps);
            }
        }
    }
}
impl TraceFacts {
    pub(crate) fn apply(&self, symbol: &str, graph: &mut Graph, diagnostics: &mut Vec<Value>) {
        let owner = format!("fn::{symbol}");
        for node in &self.nodes {
            graph.node(&node.id, &node.kind, &node.label, node.data.clone());
        }
        for edge in &self.edges {
            // Preserve observed-call occurrence IDs across cold and cached builds.
            if !graph.edges.iter().any(|existing| existing.id == edge.id) {
                graph.edges.push(edge.clone());
            }
        }
        diagnostics.extend(self.diagnostics.iter().cloned());
        if let Some(node) = graph.nodes.iter_mut().find(|n| n.id == owner) {
            for effect in &self.flow_effects {
                annotate_flow(&mut node.data["flowSteps"], effect);
            }
            clean_flow(&mut node.data["flowSteps"]);
            node.data["dbQueries"] = json!(self.queries);
            if self.cache.is_empty() {
                node.data.as_object_mut().unwrap().remove("cacheOps");
            } else {
                node.data["cacheOps"] = json!(self.cache);
            }
            if self.http.is_empty() {
                node.data.as_object_mut().unwrap().remove("httpCalls");
            } else {
                node.data["httpCalls"] = json!(self.http);
            }
            node.data["hasN1"] = json!(self.n1);
        }
        for (fact_id, (kind, members)) in &self.regions {
            let id = fact_id.strip_suffix("::rollback").unwrap_or(fact_id);
            for (position, target) in members.iter().enumerate() {
                if let Some(node) = graph.nodes.iter_mut().find(|n| &n.id == target) {
                    if !node.data["regions"].is_array() {
                        node.data["regions"] = json!([]);
                    }
                    let regions = node.data["regions"].as_array_mut().unwrap();
                    let region = json!({"id":id,"kind":kind,"position":if kind=="chain" {json!(position)}else{Value::Null},"owner":owner});
                    if let Some(existing) = regions.iter_mut().find(|r| r["id"] == id) {
                        if kind == "rollback" {
                            *existing = region;
                        }
                    } else {
                        regions.push(region);
                    }
                    node.data["inTransaction"] = json!(
                        node.data["regions"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .any(|r| r["kind"] == "transaction")
                    );
                    node.data["inRollback"] = json!(
                        node.data["regions"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .any(|r| r["kind"] == "rollback")
                    );
                }
            }
        }
    }
}
impl AnalysisCache {
    pub(crate) fn summary(&self) -> Value {
        json!({"mode":if self.reused>0{"incremental"}else{"full"},"analyzedFunctions":self.analyzed,"reusedFunctions":self.reused,"reason":self.reason,"sharedAnalysis":"rebuilt: symbol resolution, relationships, security, reachability and tabs"})
    }
}

/// A caller-selected scope cannot safely replace part of the previous graph.
#[derive(Debug)]
pub struct ScopedRebuildNotApplicable(pub String);
impl std::fmt::Display for ScopedRebuildNotApplicable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for ScopedRebuildNotApplicable {}

/// Rebuild source facts while requiring the previous call graph to remain valid.
/// Does not publish a snapshot. Callers may fall back to a full scan on rejection.
/// Paths are canonicalized before validation, so aliases cannot create an empty scope.
pub fn scoped_rebuild(
    project: &std::path::Path,
    files: &[std::path::PathBuf],
    previous: &crate::graph::Scan,
) -> crate::Result<crate::graph::Scan> {
    use std::collections::BTreeSet;
    let reject = |message: &str| -> Box<dyn std::error::Error + Send + Sync> {
        Box::new(ScopedRebuildNotApplicable(message.into()))
    };
    if files.is_empty() {
        return Err(reject("A scoped rebuild requires at least one source file"));
    }
    let root = project.canonicalize()?;
    if previous.graph.meta["root"].as_str() != Some(root.to_string_lossy().as_ref()) {
        return Err(reject("The previous graph belongs to a different project"));
    }
    let mut scope = BTreeSet::new();
    for file in files {
        let file = if file.is_absolute() {
            file.clone()
        } else {
            root.join(file)
        };
        let path = file
            .canonicalize()
            .map_err(|_| reject("Scope names a missing source file"))?;
        if !path.starts_with(&root)
            || !path.is_file()
            || path.extension().and_then(|e| e.to_str()) != Some("rs")
        {
            return Err(reject(
                "Scope must name Rust source files inside the selected project",
            ));
        }
        scope.insert(
            path.strip_prefix(&root)?
                .to_string_lossy()
                .replace('\\', "/"),
        );
    }
    let before = crate::store::input_fingerprint(&root, None)?;
    let next = crate::scan_cached(&root, previous.analysis_cache.as_ref())?;
    if before != crate::store::input_fingerprint(&root, None)? {
        return Err(reject("Source changed during scoped analysis"));
    }
    if let (Some(old), Some(new)) = (&previous.analysis_cache, &next.analysis_cache) {
        let all: BTreeSet<_> = old.files.keys().chain(new.files.keys()).collect();
        if all
            .into_iter()
            .any(|file| old.files.get(file) != new.files.get(file) && !scope.contains(file))
        {
            return Err(reject("Inputs outside the requested scope changed"));
        }
    } else {
        return Err(reject("Scoped analysis requires source provenance"));
    }
    if next.graph.edges != previous.graph.edges {
        return Err(reject("Call graph changed; perform a full rebuild"));
    }
    Ok(next)
}
