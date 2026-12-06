//! Rust policies bind abilities to explicit typed subjects, not PHP naming/registry guesses.
use super::*;
use crate::graph::Graph as BrainGraph;
use serde_json::json;
fn subject(source: &Source, module: &str, ty: &Type) -> Option<String> {
    match ty {
        Type::Reference(r) => subject(source, module, &r.elem),
        Type::Path(p) => {
            let symbol = source.resolve(module, &path_string(&p.path))?;
            if source.models.contains_key(&symbol) {
                Some(symbol)
            } else {
                first_type(&p.path).and_then(|t| subject(source, module, t))
            }
        }
        _ => None,
    }
}
impl Source {
    pub(super) fn add_policies(&self, graph: &mut BrainGraph) {
        let mut bindings: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for (item, module, _) in &self.items {
            let Item::Impl(implementation) = item else {
                continue;
            };
            if has_cfg(&implementation.attrs)
                || !implementation.attrs.iter().any(|a| {
                    self.resolve(module, &path_string(a.path())).as_deref()
                        == Some("laravel::auth::policy")
                })
            {
                continue;
            }
            let Type::Path(owner) = implementation.self_ty.as_ref() else {
                continue;
            };
            let Some(owner) = self.resolve(module, &path_string(&owner.path)) else {
                continue;
            };
            let subjects = bindings.entry(owner).or_default();
            for item in &implementation.items {
                let ImplItem::Fn(method) = item else { continue };
                if has_cfg(&method.attrs)
                    || method.sig.ident == "before"
                    || method.sig.receiver().is_some()
                {
                    continue;
                }
                if let Some(FnArg::Typed(arg)) = method.sig.inputs.iter().nth(1)
                    && let Some(model) = subject(self, module, &arg.ty)
                {
                    subjects.insert(model);
                }
            }
        }
        for (owner, subjects) in bindings {
            let id = format!("type::{owner}");
            let Some(node) = graph.nodes.iter_mut().find(|n| n.id == id) else {
                continue;
            };
            node.kind = "policy".into();
            node.data["subjects"] = json!(subjects);
            for model in subjects {
                graph.edge(
                    &format!("model::{model}"),
                    &id,
                    "authorized by",
                    "model-to-policy",
                );
            }
        }
    }
}
