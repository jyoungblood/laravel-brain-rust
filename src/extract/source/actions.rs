//! Action placement is a fallback classification, never stronger than a model/job/request.
use super::*;
use crate::graph::Graph;
use serde_json::json;
impl Source {
    pub(super) fn add_actions(&self, graph: &mut Graph) {
        let manifest = fs::read_to_string(self.root.join("Cargo.toml"))
            .ok()
            .and_then(|s| toml::from_str::<toml::Value>(&s).ok());
        let settings = manifest
            .as_ref()
            .and_then(|m| m.get("package"))
            .and_then(|p| p.get("metadata"))
            .and_then(|m| m.get("laravel-brain"))
            .and_then(|b| b.get("actions"));
        if settings
            .and_then(|s| s.get("enabled"))
            .and_then(|v| v.as_bool())
            == Some(false)
        {
            return;
        }
        let configured = settings.and_then(|s| s.get("paths"));
        let defaults = ["src/actions".to_owned()];
        let paths = configured
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_else(|| defaults.to_vec());
        let mut action_ids = BTreeSet::new();
        for node in &mut graph.nodes {
            if node.kind != "service"
                || node.data["fqcn"]
                    .as_str()
                    .is_some_and(|owner| self.models.contains_key(owner))
            {
                continue;
            }
            let Some(file) = node.data["file"].as_str() else {
                continue;
            };
            let Some(real) = self.root.join(file).canonicalize().ok() else {
                continue;
            };
            let Ok(relative) = real.strip_prefix(&self.root) else {
                continue;
            };
            let relative = relative.to_string_lossy().replace('\\', "/");
            let inline_default = configured.is_none()
                && ["src/lib.rs", "src/main.rs"].contains(&file)
                && node.data["fqcn"]
                    .as_str()
                    .is_some_and(|s| s.split("::").any(|p| p == "actions"));
            if inline_default || paths.iter().any(|p| contains(p, &relative)) {
                node.kind = "action_class".into();
                action_ids.insert(node.id.clone());
            }
        }
        let mut entries = BTreeMap::<String, BTreeSet<String>>::new();
        for node in &graph.nodes {
            if node.kind != "action_class" || node.data["visibility"] != "public" {
                continue;
            }
            if let (Some(owner), Some(method)) =
                (node.data["fqcn"].as_str(), node.data["method"].as_str())
                && ["call", "handle", "execute"].contains(&method)
            {
                entries
                    .entry(owner.into())
                    .or_default()
                    .insert(method.into());
            }
        }
        for node in &mut graph.nodes {
            if node.kind == "action_class"
                && let Some(entries) = node.data["fqcn"].as_str().and_then(|s| entries.get(s))
                && entries.len() == 1
            {
                node.data["entryMethod"] = json!(entries.first());
            }
        }
        let runs = graph
            .edges
            .iter()
            .filter(|e| action_ids.contains(&e.target) && e.kind == "calls")
            .map(|e| (e.source.clone(), e.target.clone(), e.kind.clone()))
            .collect::<Vec<_>>();
        graph
            .edges
            .retain(|e| !(action_ids.contains(&e.target) && e.kind == "calls"));
        for (source, target, kind) in runs {
            graph.edge(&source, &target, "runs", &kind);
        }
    }
}
fn contains(pattern: &str, file: &str) -> bool {
    let pattern = pattern.trim_start_matches("./").trim_end_matches('/');
    if pattern.is_empty() || pattern.starts_with('/') || pattern.split('/').any(|s| s == "..") {
        return false;
    }
    let roots = pattern.split('/').collect::<Vec<_>>();
    let parts = file.split('/').collect::<Vec<_>>();
    roots.len() < parts.len()
        && roots
            .iter()
            .zip(parts)
            .all(|(pattern, part)| wildcard(pattern, part))
}
fn wildcard(pattern: &str, text: &str) -> bool {
    if !pattern.contains('*') {
        return pattern == text;
    }
    let mut rest = text;
    let mut first = true;
    for part in pattern.split('*') {
        if part.is_empty() {
            first = false;
            continue;
        }
        let Some(index) = rest.find(part) else {
            return false;
        };
        if first && index != 0 {
            return false;
        }
        rest = &rest[index + part.len()..];
        first = false;
    }
    pattern.ends_with('*') || rest.is_empty()
}
