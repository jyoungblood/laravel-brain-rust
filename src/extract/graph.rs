use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct Location {
    pub file: String,
    pub line: usize,
    pub column: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Evidence {
    pub kind: String,
    pub rule: String,
    pub location: Option<Location>,
    /// JSON pointer into the unmodified route:list capture for registrations.
    pub pointer: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DeclaredValue {
    pub value: String,
    pub origin: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Field {
    pub name: String,
    pub rust_type: String,
    pub location: Location,
    pub relationship: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Node {
    pub id: String,
    pub kind: String,
    pub label: String,
    pub symbol: Option<String>,
    pub location: Option<Location>,
    pub fields: Vec<Field>,
    pub table: Option<DeclaredValue>,
    pub route: Option<RegisteredRoute>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Edge {
    pub id: String,
    pub from: String,
    pub to: String,
    pub kind: String,
    pub field: Option<String>,
    pub keys: BTreeMap<String, DeclaredValue>,
    pub cardinality: Option<String>,
    pub evidence: Vec<Evidence>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct Notice {
    pub code: String,
    pub subject: String,
    pub message: String,
    pub next_action: String,
    pub location: Option<Location>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Graph {
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    pub notices: Vec<Notice>,
}

impl Graph {
    pub fn notice(&mut self, code: &str, subject: &str, message: &str, location: Option<Location>) {
        self.notices.push(Notice {
            code: code.into(), subject: subject.into(), message: message.into(), location,
            next_action: "Inspect the declaration; add a focused fixture before extending this extraction rule.".into(),
        });
    }

    pub fn normalize(&mut self) {
        self.nodes.sort_by(|a, b| a.id.cmp(&b.id));
        self.edges.sort_by(|a, b| a.id.cmp(&b.id));
        self.notices.sort();
        self.notices.dedup();
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RegisteredRoute {
    pub methods: Vec<String>,
    pub uri: String,
    pub domain: Option<String>,
    pub handler: String,
    pub middleware: Vec<String>,
    #[serde(default)]
    pub excluded_middleware: Vec<String>,
}
