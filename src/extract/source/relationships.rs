//! Recognize model-owned, typed query builders without running model code.
use super::effects::{literal, unwrap};
use super::*;

impl Source {
    pub(super) fn add_builder_relationships(&self, graph: &mut Graph) {
        for (item, module, file) in &self.items {
            let Item::Impl(implementation) = item else {
                continue;
            };
            let Type::Path(owner) = implementation.self_ty.as_ref() else {
                continue;
            };
            let Some(owner) = self
                .resolve(module, &path_string(&owner.path))
                .filter(|s| self.models.contains_key(s))
            else {
                continue;
            };
            if has_cfg(&implementation.attrs) {
                continue;
            }
            for item in &implementation.items {
                let ImplItem::Fn(method) = item else { continue };
                if has_cfg(&method.attrs)
                    || !method
                        .sig
                        .inputs
                        .iter()
                        .any(|a| matches!(a, FnArg::Receiver(_)))
                {
                    continue;
                }
                let ReturnType::Type(_, output) = &method.sig.output else {
                    continue;
                };
                let Type::Path(output) = output.as_ref() else {
                    continue;
                };
                if self.resolve(module, &path_string(&output.path)).as_deref()
                    != Some("laravel::db::Builder")
                {
                    continue;
                }
                let Some(Type::Path(target)) = first_type(&output.path) else {
                    continue;
                };
                let Some(target) = self
                    .resolve(module, &path_string(&target.path))
                    .filter(|s| self.models.contains_key(s))
                else {
                    continue;
                };
                let mut facts = BuilderFacts {
                    source: self,
                    module,
                    target: &target,
                    query: false,
                    join: None,
                    self_comparison: None,
                    target_comparison: None,
                };
                facts.visit_block(&method.block);
                let Some((column, local_key)) = facts.self_comparison else {
                    continue;
                };
                if !facts.query {
                    continue;
                }
                let mut keys = BTreeMap::new();
                let kind = if let Some(pivot) = facts.join {
                    // A typed query plus a pivot join and an equality back to self is
                    // a many-to-many relationship; a mere return type is insufficient.
                    if !column.starts_with(&format!("{pivot}.")) {
                        continue;
                    }
                    keys.insert("table".into(), declared(pivot));
                    keys.insert(
                        "foreign_join_key".into(),
                        declared(column.rsplit('.').next().unwrap().into()),
                    );
                    if let Some((pivot_key, related_key)) = facts.target_comparison {
                        keys.insert(
                            "related_join_key".into(),
                            declared(pivot_key.rsplit('.').next().unwrap().into()),
                        );
                        keys.insert("related_key".into(), declared(related_key));
                    }
                    "belongs_to_many"
                } else if local_key.ends_with("_id") || local_key.ends_with("_uuid") {
                    keys.insert("foreign_key".into(), declared(local_key.clone()));
                    keys.insert("owner_key".into(), declared(column));
                    "belongs_to"
                } else {
                    keys.insert("foreign_key".into(), declared(column));
                    "has_many"
                };
                if kind != "belongs_to" {
                    keys.insert("local_key".into(), declared(local_key));
                }
                graph.edges.push(Edge {
                    id: format!("relationship:{owner}::{}", method.sig.ident),
                    from: format!("model:{owner}"),
                    to: format!("model:{target}"),
                    kind: kind.into(),
                    field: Some(method.sig.ident.to_string()),
                    keys,
                    cardinality: Some(
                        if kind == "belongs_to" {
                            "zero_or_one"
                        } else {
                            "many"
                        }
                        .into(),
                    ),
                    evidence: vec![Evidence {
                        kind: "source_query_structure".into(),
                        rule: "laravel-0.2/typed-builder-self-key/v1".into(),
                        location: Some(location(file, method.span())),
                        pointer: None,
                    }],
                });
            }
        }
    }
}
fn declared(value: String) -> DeclaredValue {
    DeclaredValue {
        value,
        origin: "source-query".into(),
    }
}
fn self_field(expr: &Expr) -> Option<String> {
    if let Expr::Field(field) = unwrap(expr)
        && let Expr::Path(p) = unwrap(&field.base)
        && p.path.is_ident("self")
        && let Member::Named(member) = &field.member
    {
        return Some(member.to_string());
    }
    None
}
struct BuilderFacts<'a> {
    source: &'a Source,
    module: &'a str,
    target: &'a str,
    query: bool,
    join: Option<String>,
    self_comparison: Option<(String, String)>,
    target_comparison: Option<(String, String)>,
}
impl BuilderFacts<'_> {
    fn target_field(&self, expr: &Expr) -> Option<String> {
        let Expr::Path(p) = unwrap(expr) else {
            return None;
        };
        let path = path_string(&p.path);
        let (owner, field) = path.rsplit_once("::")?;
        (self.source.resolve(self.module, owner).as_deref() == Some(self.target))
            .then(|| field.into())
    }
    fn column(&self, expr: &Expr) -> Option<String> {
        if let Some(field) = self.target_field(expr) {
            return Some(field);
        }
        if let Expr::Call(c) = unwrap(expr)
            && let Expr::Path(p) = c.func.as_ref()
            && p.path.segments.last().is_some_and(|s| s.ident == "col")
        {
            return c.args.first().and_then(literal);
        }
        None
    }
}
impl<'ast> Visit<'ast> for BuilderFacts<'_> {
    fn visit_expr_call(&mut self, call: &'ast ExprCall) {
        if let Expr::Path(p) = call.func.as_ref() {
            let path = path_string(&p.path);
            if let Some(owner) = path.strip_suffix("::query")
                && self.source.resolve(self.module, owner).as_deref() == Some(self.target)
            {
                self.query = true;
            }
        }
        syn::visit::visit_expr_call(self, call);
    }
    fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
        if call.method == "join" {
            self.join = call.args.first().and_then(literal);
        }
        if call.method == "eq"
            && let Some(right) = call.args.first()
        {
            for (left, right) in [
                (call.receiver.as_ref(), right),
                (right, call.receiver.as_ref()),
            ] {
                if let Some(local) = self_field(right)
                    && let Some(column) = self.column(left)
                {
                    self.self_comparison = Some((column, local));
                }
                if let Some(target) = self.target_field(right)
                    && let Some(column) = self.column(left)
                    && column.contains('.')
                {
                    self.target_comparison = Some((column, target));
                }
            }
        }
        syn::visit::visit_expr_method_call(self, call);
    }
}
