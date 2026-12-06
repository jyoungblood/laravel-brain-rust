//! Explicit validation declarations and source-visible dynamic rule hooks.
use super::*;
use crate::graph::Graph as BrainGraph;
use serde_json::{Value, json};
impl Source {
    pub(super) fn add_validation_rules(&self, graph: &mut BrainGraph) {
        for node in graph
            .nodes
            .iter_mut()
            .filter(|n| n.kind == "validation_request")
        {
            node.data["hasValidationRules"] = json!(
                node.data["validationRules"]
                    .as_array()
                    .is_some_and(|r| !r.is_empty())
            );
        }
        for (item, module, _) in &self.items {
            let Item::Impl(implementation) = item else {
                continue;
            };
            let Some((_, contract, _)) = &implementation.trait_ else {
                continue;
            };
            if self.resolve(module, &path_string(contract)).as_deref()
                != Some("laravel::validation::ValidatesRequest")
            {
                continue;
            }
            let Type::Path(owner) = implementation.self_ty.as_ref() else {
                continue;
            };
            let Some(owner) = self.resolve(module, &path_string(&owner.path)) else {
                continue;
            };
            for member in &implementation.items {
                let ImplItem::Fn(method) = member else {
                    continue;
                };
                if method.sig.ident != "rules" || has_cfg(&method.attrs) {
                    continue;
                }
                let Some(node) = graph
                    .nodes
                    .iter_mut()
                    .find(|n| n.id == format!("type::{owner}"))
                else {
                    continue;
                };
                node.data["hasValidationRules"] = json!(true);
                struct Fields {
                    rows: Vec<Value>,
                    binding: Option<String>,
                }
                impl<'ast> Visit<'ast> for Fields {
                    fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
                        syn::visit::visit_expr_method_call(self, call);
                        let mut root = call.receiver.as_ref();
                        while let Expr::MethodCall(inner) = root {
                            root = &inner.receiver;
                        }
                        let is_rules = matches!(root, Expr::Path(path) if self.binding.as_ref().is_some_and(|name|path.path.is_ident(name)));
                        if is_rules && call.method == "field" && call.args.len() == 2 {
                            let field = match &call.args[0] {
                                Expr::Lit(ExprLit {
                                    lit: Lit::Str(s), ..
                                }) => s.value(),
                                other => other.to_token_stream().to_string(),
                            };
                            self.rows.push(json!({"field":field,"rules":call.args[1].to_token_stream().to_string(),"source":"rules hook"}));
                        }
                    }
                }
                let binding = method.sig.inputs.iter().find_map(|arg| {
                    let FnArg::Typed(arg) = arg else { return None };
                    let Type::Path(path) = arg.ty.as_ref() else {
                        return None;
                    };
                    if self.resolve(module, &path_string(&path.path)).as_deref()
                        != Some("laravel::validation::Rules")
                    {
                        return None;
                    }
                    if let Pat::Ident(pattern) = arg.pat.as_ref() {
                        Some(pattern.ident.to_string())
                    } else {
                        None
                    }
                });
                let mut fields = Fields {
                    rows: vec![],
                    binding,
                };
                fields.visit_block(&method.block);
                if !node.data["validationRules"].is_array() {
                    node.data["validationRules"] = json!([]);
                }
                node.data["validationRules"]
                    .as_array_mut()
                    .unwrap()
                    .extend(fields.rows);
            }
        }
    }
}
