//! Declaration identity and native Rust composition, independent of invocation tracing.
use super::*;
use crate::graph::Graph as BrainGraph;
use serde_json::json;
impl Source {
    pub fn decorate_inventory(&self, graph: &mut BrainGraph) {
        for (item, module, _) in &self.items {
            if has_cfg(match item {
                Item::Struct(i) => &i.attrs,
                Item::Enum(i) => &i.attrs,
                Item::Trait(i) => &i.attrs,
                _ => continue,
            }) {
                continue;
            }
            let (ident, surface) = match item {
                Item::Struct(i) => (i.ident.to_string(), "struct"),
                Item::Enum(i) => (i.ident.to_string(), "enum"),
                Item::Trait(i) => (i.ident.to_string(), "trait"),
                _ => continue,
            };
            let symbol = format!("{module}::{ident}");
            let id = format!(
                "{}::{symbol}",
                if self.models.contains_key(&symbol) {
                    "model"
                } else {
                    "type"
                }
            );
            if let Some(node) = graph.nodes.iter_mut().find(|n| n.id == id) {
                node.data["surface"] = json!(surface);
                if surface == "struct" && node.kind == "action" {
                    node.kind = "controller".into();
                }
            }
            if let Item::Trait(t) = item {
                let supers: Vec<_> = t
                    .supertraits
                    .iter()
                    .filter_map(|bound| {
                        if let TypeParamBound::Trait(t) = bound {
                            self.resolve(module, &path_string(&t.path))
                        } else {
                            None
                        }
                    })
                    .collect();
                if let Some(node) = graph.nodes.iter_mut().find(|n| n.id == id) {
                    node.data["supertraits"] = json!(supers);
                }
                for target in supers {
                    let target = format!("type::{target}");
                    if graph.nodes.iter().any(|n| n.id == target) {
                        graph.edge(&id, &target, "extends", "implements");
                    }
                }
            }
        }
        let mut implementations = BTreeMap::<String, BTreeSet<String>>::new();
        for (item, module, _) in &self.items {
            let Item::Impl(i) = item else {
                continue;
            };
            if has_cfg(&i.attrs) {
                continue;
            }
            let Some((_, path, _)) = &i.trait_ else {
                continue;
            };
            let Some(owner) = brain::type_path(&i.self_ty).and_then(|p| self.resolve(module, &p))
            else {
                continue;
            };
            let Some(target) = self.resolve(module, &path_string(path)) else {
                continue;
            };
            implementations.entry(owner).or_default().insert(target);
        }
        for (symbol, traits) in implementations {
            let id = format!(
                "{}::{symbol}",
                if self.models.contains_key(&symbol) {
                    "model"
                } else {
                    "type"
                }
            );
            if let Some(node) = graph.nodes.iter_mut().find(|n| n.id == id) {
                node.data["implements"] = json!(traits);
                if traits.contains("laravel::foundation::ServiceProvider") {
                    let keys: BTreeSet<_> = node.data["bindings"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|b| b["abstract"].as_str())
                        .collect();
                    node.data["provider"] = json!({"deferred":false,"bindingKeys":keys,"evidence":"Rust ServiceProvider hooks are eager; factories may build lazily"});
                }
                if traits.contains("std::error::Error") || traits.contains("core::error::Error") {
                    node.kind = "exception".into();
                }
            }
            for target in traits {
                let target = format!("type::{target}");
                if graph.nodes.iter().any(|n| n.id == id)
                    && graph.nodes.iter().any(|n| n.id == target)
                {
                    graph.edge(&id, &target, "implements", "implements");
                }
            }
        }
    }
}
