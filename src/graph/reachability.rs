//! Source reachability inventory. Findings describe paths the analyzer followed,
//! never whether a declaration can execute at runtime.
use super::Graph;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeclaredSymbol {
    pub fqcn: String,
    pub file: String,
    pub kind: String,
    pub unfollowable_references: Vec<String>,
    pub tracer_blind: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EntryPoint {
    pub kind: String,
    pub label: String,
    pub fqcn: Option<String>,
    pub node_ids: Vec<String>,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub entry_points: Vec<EntryPoint>,
    pub unreached: Vec<DeclaredSymbol>,
    pub classes_declared: usize,
    pub classes_reached: usize,
}
impl Report {
    pub fn analyze(
        graph: &Graph,
        entry_points: Vec<EntryPoint>,
        inventory: Vec<DeclaredSymbol>,
    ) -> Self {
        let mut reached_symbols: BTreeSet<String> =
            entry_points.iter().filter_map(|e| e.fqcn.clone()).collect();
        let mut queue: VecDeque<_> = entry_points
            .iter()
            .flat_map(|e| e.node_ids.clone())
            .collect();
        for node in &graph.nodes {
            if ["fqcn", "symbol"].iter().any(|key| {
                node.data[key]
                    .as_str()
                    .is_some_and(|s| reached_symbols.contains(s))
            }) {
                queue.push_back(node.id.clone());
            }
        }
        let mut reached = BTreeSet::new();
        while let Some(id) = queue.pop_front() {
            if !reached.insert(id.clone()) {
                continue;
            }
            if let Some(node) = graph.nodes.iter().find(|n| n.id == id) {
                for key in ["fqcn", "symbol"] {
                    if let Some(s) = node.data[key].as_str() {
                        reached_symbols.insert(s.into());
                    }
                }
            }
            for edge in graph.edges.iter().filter(|e| {
                e.source == id
                    && ![
                        "controller-to-action",
                        "declares",
                        "model-relationship",
                        "implements",
                        "container-binding",
                        "provider-binding",
                    ]
                    .contains(&e.kind.as_str())
            }) {
                queue.push_back(edge.target.clone());
            }
        }
        let classes_declared = inventory.len();
        let unreached: Vec<_> = inventory
            .into_iter()
            .filter(|s| !reached_symbols.contains(&s.fqcn))
            .collect();
        Self {
            classes_reached: classes_declared - unreached.len(),
            classes_declared,
            entry_points,
            unreached,
        }
    }
    pub fn from_graph(graph: &Graph, diagnostics: &[Value]) -> Self {
        let type_symbols: BTreeSet<_> = graph
            .nodes
            .iter()
            .filter(|n| n.id.starts_with("type::") || n.id.starts_with("model::"))
            .filter_map(|n| n.data["fqcn"].as_str())
            .collect();
        let mut inventory = BTreeMap::new();
        for n in &graph.nodes {
            let name = if n.id.starts_with("type::") || n.id.starts_with("model::") {
                n.data["fqcn"].as_str()
            } else if n.id.starts_with("fn::")
                && !n.data["fqcn"]
                    .as_str()
                    .is_some_and(|s| type_symbols.contains(s))
            {
                n.data["symbol"].as_str()
            } else {
                None
            };
            let Some(fqcn) = name else { continue };
            let mut references: BTreeSet<String> = n.data["unfollowableReferences"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect();
            for e in graph
                .edges
                .iter()
                .filter(|e| e.target == n.id || (e.source == n.id && e.kind.contains("binding")))
            {
                if e.kind.contains("binding") {
                    references.insert("container-binding".into());
                }
                if e.kind == "implements" {
                    references.insert("inherited-by-reached-class".into());
                }
            }
            for d in diagnostics {
                if (d["subject"] == fqcn
                    || d["candidates"]
                        .as_array()
                        .is_some_and(|a| a.iter().any(|c| c == fqcn)))
                    && let Some(code) = d["code"].as_str()
                {
                    references.insert(code.into());
                }
            }
            inventory.insert(
                fqcn.to_owned(),
                DeclaredSymbol {
                    fqcn: fqcn.into(),
                    file: n.data["file"].as_str().unwrap_or("").into(),
                    kind: n.kind.clone(),
                    unfollowable_references: references.into_iter().collect(),
                    tracer_blind: n.data["tracerBlind"] == true
                        || ["service_provider", "exception", "trait", "enum"]
                            .contains(&n.kind.as_str()),
                },
            );
        }
        let entry_points = graph
            .nodes
            .iter()
            .filter_map(|n| {
                let kind = if ["route", "command", "schedule", "channel"].contains(&n.kind.as_str())
                {
                    n.kind.as_str()
                } else if n.kind == "listener" && n.data["listener"]["queued"] == true {
                    "queued_listener"
                } else {
                    return None;
                };
                let fqcn = if kind == "schedule" {
                    if n.data["schedule"]["type"] == "job" {
                        n.data["target"]
                            .as_str()
                            .or_else(|| n.data["schedule"]["target"].as_str())
                    } else {
                        None
                    }
                } else {
                    n.data["symbol"]
                        .as_str()
                        .or_else(|| n.data["fqcn"].as_str())
                };
                Some(EntryPoint {
                    kind: kind.into(),
                    label: n.data["signature"].as_str().unwrap_or(&n.label).into(),
                    fqcn: fqcn.map(str::to_owned),
                    node_ids: vec![n.id.clone()],
                })
            })
            .collect();
        let mut report = Self::analyze(graph, entry_points, inventory.into_values().collect());
        report.source_references(graph);
        report
    }
    fn source_references(&mut self, graph: &Graph) {
        use syn::visit::Visit;
        struct References {
            config: bool,
            strings: Vec<(String, bool)>,
        }
        impl<'ast> Visit<'ast> for References {
            fn visit_item_mod(&mut self, node: &'ast syn::ItemMod) {
                let old = self.config;
                self.config |= node.ident == "config";
                syn::visit::visit_item_mod(self, node);
                self.config = old;
            }
            fn visit_lit_str(&mut self, node: &'ast syn::LitStr) {
                self.strings.push((node.value(), self.config));
            }
        }
        let Some(root) = graph.meta["root"].as_str().map(std::path::Path::new) else {
            return;
        };
        let Ok(files) = crate::source_fingerprints(root) else {
            return;
        };
        let mut strings = Vec::new();
        for file in files.keys().filter(|f| f.ends_with(".rs")) {
            let Ok(path) = crate::intelligence::source_path(root, file) else {
                continue;
            };
            let Ok(text) = std::fs::read_to_string(path) else {
                continue;
            };
            let Ok(ast) = syn::parse_file(&text) else {
                continue;
            };
            let mut references = References {
                config: file.starts_with("config/")
                    || file.contains("/config/")
                    || file.ends_with("/config.rs"),
                strings: vec![],
            };
            references.visit_file(&ast);
            strings.extend(
                references
                    .strings
                    .into_iter()
                    .map(|(value, config)| (value, config, file.clone())),
            );
        }
        for symbol in &mut self.unreached {
            for (value, config, file) in &strings {
                // Only exact fully-qualified names count: ordinary strings such as
                // "User" cannot establish which of several types they refer to.
                if value == &symbol.fqcn && file != &symbol.file {
                    let hint = if *config { "config" } else { "class-string" }.to_string();
                    if !symbol.unfollowable_references.contains(&hint) {
                        symbol.unfollowable_references.push(hint);
                    }
                }
            }
            symbol.unfollowable_references.sort();
        }
    }
    pub fn groups(&self, blind: bool) -> Vec<(String, Vec<&DeclaredSymbol>)> {
        let mut groups: BTreeMap<String, Vec<_>> = BTreeMap::new();
        for symbol in self.unreached.iter().filter(|s| s.tracer_blind == blind) {
            groups.entry(symbol.kind.clone()).or_default().push(symbol);
        }
        let mut groups: Vec<_> = groups.into_iter().collect();
        groups.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then(a.0.cmp(&b.0)));
        groups
    }
    pub fn tab(&self, project: &str, at: &str) -> Option<Graph> {
        if self.entry_points.is_empty() && self.unreached.is_empty() {
            return None;
        }
        let mut graph = Graph::new(project, at);
        {
            let root = "reachability::entry-points";
            graph.node(
                root,
                "entry_point_group",
                format!("Entry points ({})", self.entry_points.len()),
                json!({"section":"entry-points","count":self.entry_points.len(),"classesDeclared":self.classes_declared,"classesReached":self.classes_reached}),
            );
            let mut groups: BTreeMap<&str, Vec<&EntryPoint>> = BTreeMap::new();
            for e in &self.entry_points {
                groups.entry(&e.kind).or_default().push(e);
            }
            for (kind, entries) in groups {
                let group = format!("{root}::{kind}");
                graph.node(
                    &group,
                    "entry_point_group",
                    format!("{} ({})", plural(kind), entries.len()),
                    json!({"collapsedByDefault":true,"kind":kind,"section":"entry-points","count":entries.len()}),
                );
                graph.edge(root, &group, "", "entry-point-group");
                for (index, e) in entries.iter().enumerate() {
                    let id = format!("entry::{kind}::{}::{index}", crate::digest(&e.label));
                    graph.node(
                        &id,
                        "entry_point",
                        &e.label,
                        json!({"section":"entry-points","fqcn":e.fqcn,"kind":kind,"nodeIds":e.node_ids}),
                    );
                    graph.edge(&group, &id, "", "entry-point");
                }
            }
        }
        for (blind, root, title) in [
            (
                false,
                "reachability::unreached",
                "Nothing reaches these from an entry point",
            ),
            (
                true,
                "reachability::unfollowed",
                "Outside what the tracer follows",
            ),
        ] {
            let groups = self.groups(blind);
            let count: usize = groups.iter().map(|(_, items)| items.len()).sum();
            if count == 0 {
                continue;
            }
            graph.node(
                root,
                "unreached_group",
                format!("{title} ({count})"),
                json!({"section":"unreached","count":count}),
            );
            for (kind, items) in groups {
                let group = format!("{root}::{kind}");
                graph.node(
                    &group,
                    "unreached_group",
                    format!("{} ({})", plural(&kind), items.len()),
                    json!({"collapsedByDefault":true,"kind":kind,"section":"unreached","count":items.len()}),
                );
                graph.edge(root, &group, "", "unreached-group");
                for s in items {
                    let id = format!("unreached::{}", crate::digest(&s.fqcn));
                    graph.node(&id,"unreached_class",s.fqcn.rsplit("::").next().unwrap_or(&s.fqcn),json!({"section":"unreached","fqcn":s.fqcn,"file":s.file,"kind":s.kind,"unfollowableReferences":s.unfollowable_references,"tracerBlind":s.tracer_blind,"note":"This is about paths from discovered entry points, not about whether the code runs. Source analysis cannot follow every runtime registration or generated call."}));
                    graph.edge(&group, &id, "", "unreached");
                }
            }
        }
        graph.meta["nodeCount"] = json!(graph.nodes.len());
        graph.meta["edgeCount"] = json!(graph.edges.len());
        Some(graph)
    }
}
fn plural(kind: &str) -> String {
    match kind {
        "route" => "Routes",
        "command" => "Console commands",
        "schedule" => "Scheduled entries",
        "queued_listener" => "Queued listeners",
        "service_provider" => "Service providers",
        "job" => "Jobs",
        "service" => "Services",
        "exception" => "Exceptions",
        _ => return format!("{}s", kind.replace('_', " ")),
    }
    .into()
}
