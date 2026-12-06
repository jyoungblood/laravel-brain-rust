//! Serializable graph types shared by the scanner, viewer, snapshots, and MCP.
//!
//! Nodes and edges have typed identities. Their variable metadata uses JSON to
//! preserve the upstream viewer contract across different kinds of source symbols.
pub mod reachability;
pub mod source_paths;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// A source symbol or architecture entity with a stable identifier.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Node {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub label: String,
    #[serde(default)]
    pub data: Value,
}
/// A directed, labeled relationship between two node identifiers.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Edge {
    pub id: String,
    pub source: String,
    pub target: String,
    pub label: String,
    #[serde(rename = "type")]
    pub kind: String,
}
/// An architecture graph; call [`Graph::validate`] after constructing one manually.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Graph {
    pub meta: Value,
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
}
/// A complete snapshot, including viewer tabs and the source used to build them.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Scan {
    /// Disposable implementation cache. Consumers should not depend on its layout.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub analysis_cache: Option<crate::incremental::AnalysisCache>,
    /// Viewer summary, analysis timestamp, and tab index.
    pub manifest: Value,
    /// Complete graph before per-tab filtering.
    pub graph: Graph,
    /// Graphs indexed by their manifest tab identifiers.
    pub tabs: BTreeMap<String, Graph>,
    /// Analysis limitations, unresolved symbols, and imported-report notices.
    pub diagnostics: Vec<Value>,
    /// Supported features and source-analysis boundaries for this snapshot.
    pub capabilities: Value,
    /// Source text keyed by project-relative paths, captured during analysis.
    #[serde(default)]
    pub sources: BTreeMap<String, String>,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FilePartition {
    pub nodes: Vec<String>,
    pub edges: Vec<String>,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GraphProvenance {
    pub by_file: BTreeMap<String, FilePartition>,
    pub node_file: BTreeMap<String, String>,
    pub edge_file: BTreeMap<String, String>,
}
impl GraphProvenance {
    pub fn node_ids_for_files(&self, files: &[&str]) -> BTreeSet<String> {
        files
            .iter()
            .filter_map(|file| {
                self.by_file.get(*file).or_else(|| {
                    let real = std::fs::canonicalize(file).ok()?;
                    self.by_file
                        .iter()
                        .find(|(key, _)| {
                            !key.is_empty()
                                && std::fs::canonicalize(key).ok().as_ref() == Some(&real)
                        })
                        .map(|(_, bucket)| bucket)
                })
            })
            .flat_map(|bucket| bucket.nodes.iter().cloned())
            .collect()
    }
}
fn severity_rank(level: &str) -> usize {
    ["none", "low", "medium", "high", "critical"]
        .iter()
        .position(|s| *s == level)
        .unwrap_or(0)
}
impl Graph {
    pub fn provenance(&self) -> GraphProvenance {
        let mut out = GraphProvenance::default();
        for node in &self.nodes {
            let file = node.data["file"].as_str().unwrap_or("").to_owned();
            out.node_file.insert(node.id.clone(), file.clone());
            out.by_file
                .entry(file)
                .or_default()
                .nodes
                .push(node.id.clone());
        }
        for edge in &self.edges {
            let file = out.node_file.get(&edge.source).cloned().unwrap_or_default();
            out.edge_file.insert(edge.id.clone(), file.clone());
            out.by_file
                .entry(file)
                .or_default()
                .edges
                .push(edge.id.clone());
        }
        out
    }
    pub fn isolated_node_counts(&self) -> BTreeMap<String, usize> {
        let touched: BTreeSet<_> = self
            .edges
            .iter()
            .flat_map(|e| [e.source.as_str(), e.target.as_str()])
            .collect();
        let mut counts = BTreeMap::new();
        for n in &self.nodes {
            if !touched.contains(n.id.as_str()) {
                *counts.entry(n.kind.clone()).or_default() += 1;
            }
        }
        counts
    }
    pub fn nodes_outside_tabs<'a>(
        &self,
        tabs: impl IntoIterator<Item = &'a Graph>,
    ) -> BTreeMap<String, usize> {
        let shown: BTreeSet<_> = tabs
            .into_iter()
            .flat_map(|g| g.nodes.iter().map(|n| n.id.as_str()))
            .collect();
        let mut counts = BTreeMap::new();
        for n in &self.nodes {
            if !shown.contains(n.id.as_str()) {
                *counts.entry(n.kind.clone()).or_default() += 1;
            }
        }
        counts
    }
    pub(crate) fn aggregate_security(&mut self) {
        for node in &mut self.nodes {
            if let Some(issues) = node
                .data
                .get_mut("security")
                .and_then(|s| s.get_mut("issues"))
                .and_then(Value::as_array_mut)
            {
                for issue in issues {
                    if !issue["id"].is_string() {
                        issue["id"] = json!(crate::digest(&issue.to_string()));
                    }
                }
            }
        }
        let route_ids: Vec<_> = self
            .nodes
            .iter()
            .filter(|n| n.kind == "route")
            .map(|n| n.id.clone())
            .collect();
        for id in route_ids {
            let reachable = self.reachable(std::slice::from_ref(&id), usize::MAX);
            let issues: Vec<Value> = self
                .nodes
                .iter()
                .filter(|n| reachable.contains(&n.id))
                .flat_map(|n| {
                    n.data["security"]["issues"]
                        .as_array()
                        .into_iter()
                        .flatten()
                })
                .map(|i| (i["id"].as_str().unwrap_or("").to_owned(), i.clone()))
                .collect::<BTreeMap<_, _>>()
                .into_values()
                .collect();
            if let Some(node) = self.nodes.iter_mut().find(|n| n.id == id) {
                node.data["security"]["riskLevel"] = json!(
                    issues
                        .iter()
                        .filter_map(|i| i["severity"].as_str())
                        .max_by_key(|s| severity_rank(s))
                        .unwrap_or("none")
                );
                node.data["security"]["issues"] = json!(issues);
                node.data["security"]["scope"] = json!(
                    "declared route controls and reachable source findings; possible calls are conservative and incomplete analysis is not security clearance"
                );
            }
        }
    }
    pub(crate) fn security_summary(&self) -> (usize, String) {
        let issues: Vec<_> = self
            .nodes
            .iter()
            .flat_map(|n| {
                n.data["security"]["issues"]
                    .as_array()
                    .into_iter()
                    .flatten()
            })
            .collect();
        let count = issues
            .iter()
            .map(|i| {
                i["id"]
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| i.to_string())
            })
            .collect::<BTreeSet<_>>()
            .len();
        let risk = issues
            .iter()
            .filter_map(|i| i["severity"].as_str())
            .max_by_key(|s| severity_rank(s))
            .unwrap_or("none")
            .to_owned();
        (count, risk)
    }

    /// Counts are available to callers even when empty manifest fields are omitted.
    pub fn issue_summary(&self) -> Value {
        let (security, risk) = self.security_summary();
        let n1 = self
            .nodes
            .iter()
            .filter(|n| n.data["hasN1"] == true)
            .count();
        let methods = self
            .nodes
            .iter()
            .filter(|n| n.data["fatMethod"] == true)
            .count();
        let classes = self
            .nodes
            .iter()
            .filter(|n| n.data["fatClass"] == true)
            .count();
        json!({"issueCount":security+n1+methods+classes,"securityCount":security,"riskLevel":risk,"n1Count":n1,"fatMethodCount":methods,"fatClassCount":classes})
    }
    pub fn issue_manifest_fields(&self) -> Value {
        let mut summary = self.issue_summary();
        if summary["issueCount"] == 0 {
            summary.as_object_mut().unwrap().remove("issueCount");
            summary.as_object_mut().unwrap().remove("riskLevel");
        }
        summary
    }
    /// Preserve the supplied model order; the scanner canonicalizes the full graph
    /// before splitting, while callers with an explicit order retain it.
    pub fn model_erd(&self) -> Self {
        let ids = self
            .nodes
            .iter()
            .filter(|n| n.kind == "model")
            .map(|n| n.id.clone())
            .collect();
        let mut graph = self.subset(&ids);
        graph.edges.retain(|e| e.kind == "model-relationship");
        for edge in &mut graph.edges {
            edge.kind = "relationship".into();
        }
        for node in &mut graph.nodes {
            if let Some(data) = node.data.as_object_mut() {
                data.remove("regions");
            }
        }
        graph.meta["nodeCount"] = json!(graph.nodes.len());
        graph.meta["edgeCount"] = json!(graph.edges.len());
        graph
    }
    pub fn new(project: &str, at: &str) -> Self {
        Self {
            meta: json!({"project":project,"analyzedAt":at,"nodeCount":0,"edgeCount":0}),
            nodes: vec![],
            edges: vec![],
        }
    }
    pub fn node(
        &mut self,
        id: impl Into<String>,
        kind: &str,
        label: impl Into<String>,
        data: Value,
    ) {
        let id = id.into();
        if !self.nodes.iter().any(|n| n.id == id) {
            self.nodes.push(Node {
                id,
                kind: kind.into(),
                label: label.into(),
                data,
            });
        }
    }
    pub fn edge(&mut self, source: &str, target: &str, label: &str, kind: &str) {
        let id = format!(
            "edge::{}",
            crate::digest(&format!("{source}\0{target}\0{label}\0{kind}"))
        );
        if !self.edges.iter().any(|e| e.id == id) {
            self.edges.push(Edge {
                id,
                source: source.into(),
                target: target.into(),
                label: label.into(),
                kind: kind.into(),
            });
        }
    }
    /// An observed call may occur repeatedly; structural edge insertion remains
    /// idempotent through `edge`, while callsite occurrences retain multiplicity.
    pub fn edge_occurrence(&mut self, source: &str, target: &str, label: &str, kind: &str) {
        let base = format!(
            "edge::{}",
            crate::digest(&format!("{source}\0{target}\0{label}\0{kind}"))
        );
        let mut id = base.clone();
        let mut occurrence = 1;
        while self.edges.iter().any(|e| e.id == id) {
            id = format!("{base}::{occurrence}");
            occurrence += 1;
        }
        self.edges.push(Edge {
            id,
            source: source.into(),
            target: target.into(),
            label: label.into(),
            kind: kind.into(),
        });
    }
    pub fn normalize(&mut self) {
        self.nodes.sort_by(|a, b| a.id.cmp(&b.id));
        self.edges.sort_by(|a, b| a.id.cmp(&b.id));
        self.meta["nodeCount"] = json!(self.nodes.len());
        self.meta["edgeCount"] = json!(self.edges.len());
    }
    pub fn reachable(&self, seeds: &[String], depth: usize) -> BTreeSet<String> {
        let mut seen = BTreeSet::new();
        let mut queue: VecDeque<_> = seeds.iter().map(|s| (s.clone(), 0)).collect();
        while let Some((id, level)) = queue.pop_front() {
            if !seen.insert(id.clone()) || level >= depth {
                continue;
            }
            for edge in &self.edges {
                if edge.source == id
                    && edge.kind != "controller-to-action"
                    && edge.kind != "declares"
                    && edge.kind != "model-relationship"
                {
                    queue.push_back((edge.target.clone(), level + 1));
                }
            }
        }
        seen
    }
    pub fn subset(&self, ids: &BTreeSet<String>) -> Self {
        let mut graph = Self {
            meta: self.meta.clone(),
            nodes: self
                .nodes
                .iter()
                .filter(|n| ids.contains(&n.id))
                .cloned()
                .collect(),
            edges: self
                .edges
                .iter()
                .filter(|e| ids.contains(&e.source) && ids.contains(&e.target))
                .cloned()
                .collect(),
        };
        // Region membership belongs to the invocation containing the span, not to a
        // globally shared model/event card. Drop spans whose owner is absent here.
        for node in &mut graph.nodes {
            if let Some(regions) = node.data["regions"].as_array_mut() {
                regions.retain(|r| r["owner"].as_str().is_some_and(|owner| ids.contains(owner)));
            }
        }
        graph.meta["nodeCount"] = json!(graph.nodes.len());
        graph.meta["edgeCount"] = json!(graph.edges.len());
        graph
    }
    pub fn validate(&self) -> crate::Result<()> {
        let ids: BTreeSet<_> = self.nodes.iter().map(|n| &n.id).collect();
        if ids.len() != self.nodes.len() {
            return Err("Duplicate node IDs".into());
        }
        for edge in &self.edges {
            if !ids.contains(&edge.source) || !ids.contains(&edge.target) {
                return Err(format!("Dangling edge {}", edge.id).into());
            }
        }
        Ok(())
    }
}
