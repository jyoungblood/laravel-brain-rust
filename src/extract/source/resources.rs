//! Native JSON response resources. Only source-visible serialization is described.
use super::*;
use crate::graph::Graph as BrainGraph;
use serde_json::{Value, json};
fn type_symbols(source: &Source, module: &str, ty: &Type, out: &mut BTreeSet<String>) {
    if let Type::Path(p) = ty {
        if let Some(name) = source.resolve(module, &path_string(&p.path)) {
            out.insert(name);
        }
        for segment in &p.path.segments {
            if let PathArguments::AngleBracketed(args) = &segment.arguments {
                for arg in &args.args {
                    if let GenericArgument::Type(t) = arg {
                        type_symbols(source, module, t, out);
                    }
                }
            }
        }
    }
    if let Type::Reference(r) = ty {
        type_symbols(source, module, &r.elem, out)
    }
}
fn response_types(source: &Source, module: &str, ty: &Type, out: &mut BTreeSet<String>) {
    if let Type::Path(p) = ty {
        let name = source.resolve(module, &path_string(&p.path));
        if matches!(
            name.as_deref(),
            Some("laravel::http::Json" | "laravel::http::Created")
        ) {
            for segment in &p.path.segments {
                if let PathArguments::AngleBracketed(args) = &segment.arguments {
                    for arg in &args.args {
                        if let GenericArgument::Type(t) = arg {
                            type_symbols(source, module, t, out);
                        }
                    }
                }
            }
        } else {
            for segment in &p.path.segments {
                if let PathArguments::AngleBracketed(args) = &segment.arguments {
                    for arg in &args.args {
                        if let GenericArgument::Type(t) = arg {
                            response_types(source, module, t, out);
                        }
                    }
                }
            }
        }
    }
}
fn renamed(field: &str, rule: Option<&str>) -> String {
    let words: Vec<_> = field.split('_').collect();
    let pascal = || {
        words
            .iter()
            .map(|w| {
                let mut c = w.chars();
                c.next()
                    .map(|h| h.to_uppercase().collect::<String>() + c.as_str())
                    .unwrap_or_default()
            })
            .collect::<String>()
    };
    match rule {
        Some("camelCase") => {
            let value = pascal();
            let mut c = value.chars();
            c.next()
                .map(|h| h.to_lowercase().collect::<String>() + c.as_str())
                .unwrap_or_default()
        }
        Some("PascalCase") => pascal(),
        Some("UPPERCASE" | "SCREAMING_SNAKE_CASE") => field.to_uppercase(),
        Some("lowercase") => field.to_lowercase(),
        Some("kebab-case") => field.replace('_', "-"),
        Some("SCREAMING-KEBAB-CASE") => field.replace('_', "-").to_uppercase(),
        _ => field.to_owned(),
    }
}
fn settings(attrs: &[Attribute]) -> BTreeMap<String, String> {
    attrs
        .iter()
        .filter(|a| a.path().is_ident("serde"))
        .filter_map(|a| pairs(a).ok())
        .flatten()
        .collect()
}
fn serialize_struct(source: &Source, module: &str, item: &ItemStruct) -> bool {
    item.attrs
        .iter()
        .filter(|a| a.path().is_ident("derive"))
        .any(|a| {
            a.parse_args_with(syn::punctuated::Punctuated::<syn::Path, Token![,]>::parse_terminated)
                .is_ok_and(|paths| {
                    paths.iter().any(|p| {
                        source.resolve(module, &path_string(p)).as_deref()
                            == Some("serde::Serialize")
                    })
                })
        })
}
fn json_keys(mac: &Macro) -> Option<Vec<Value>> {
    let mut outer = mac.tokens.clone().into_iter();
    let proc_macro2::TokenTree::Group(group) = outer.next()? else {
        return None;
    };
    if group.delimiter() != proc_macro2::Delimiter::Brace || outer.next().is_some() {
        return None;
    }
    let mut rows = vec![];
    let mut tokens = group.stream().into_iter().peekable();
    while tokens.peek().is_some() {
        let mut key = proc_macro2::TokenStream::new();
        for token in tokens.by_ref() {
            if matches!(&token, proc_macro2::TokenTree::Punct(p) if p.as_char()==':') {
                break;
            }
            key.extend([token]);
        }
        let mut value = proc_macro2::TokenStream::new();
        for token in tokens.by_ref() {
            if matches!(&token, proc_macro2::TokenTree::Punct(p) if p.as_char()==',') {
                break;
            }
            value.extend([token]);
        }
        if key.is_empty() || value.is_empty() {
            return None;
        }
        let key = syn::parse2::<syn::LitStr>(key.clone())
            .map(|k| k.value())
            .unwrap_or_else(|_| key.to_string());
        rows.push(json!({"key":key,"value":value.to_string()}));
    }
    Some(rows)
}
struct ResponseValues<'a> {
    source: &'a Source,
    module: &'a str,
    rows: Vec<Value>,
}
impl<'ast> Visit<'ast> for ResponseValues<'_> {
    fn visit_expr_call(&mut self, call: &'ast ExprCall) {
        if let Expr::Path(path) = call.func.as_ref()
            && matches!(
                self.source
                    .resolve(self.module, &path_string(&path.path))
                    .as_deref(),
                Some("laravel::http::Json" | "laravel::http::Created")
            )
            && let Some(Expr::Macro(mac)) = call.args.first()
            && self
                .source
                .resolve(self.module, &path_string(&mac.mac.path))
                .as_deref()
                == Some("serde_json::json")
            && let Some(rows) = json_keys(&mac.mac)
        {
            self.rows.extend(rows);
        }
        syn::visit::visit_expr_call(self, call);
    }
}
impl Source {
    pub(super) fn add_resources(&self, graph: &mut BrainGraph) {
        let custom: BTreeSet<String> = self
            .items
            .iter()
            .filter_map(|(item, module, _)| {
                let Item::Impl(i) = item else { return None };
                if has_cfg(&i.attrs) {
                    return None;
                }
                let (_, contract, _) = i.trait_.as_ref()?;
                if self.resolve(module, &path_string(contract)).as_deref()
                    != Some("serde::Serialize")
                {
                    return None;
                }
                let Type::Path(owner) = i.self_ty.as_ref() else {
                    return None;
                };
                self.resolve(module, &path_string(&owner.path))
            })
            .collect();
        let structs: BTreeMap<_, _> = self
            .items
            .iter()
            .filter_map(|(item, module, _)| {
                if let Item::Struct(s) = item
                    && (serialize_struct(self, module, s)
                        || custom.contains(&format!("{module}::{}", s.ident)))
                    && !has_cfg(&s.attrs)
                {
                    return Some((format!("{module}::{}", s.ident), (s, module)));
                }
                None
            })
            .collect();
        let mut roots: Vec<(String, BTreeSet<String>)> = vec![];
        let mut payloads: BTreeMap<String, Vec<Value>> = BTreeMap::new();
        for (item, module, _) in &self.items {
            match item {
                Item::Fn(f) => {
                    let mut types = BTreeSet::new();
                    if let ReturnType::Type(_, t) = &f.sig.output {
                        response_types(self, module, t, &mut types);
                    }
                    let id = format!("fn::{module}::{}", f.sig.ident);
                    let mut values = ResponseValues {
                        source: self,
                        module,
                        rows: vec![],
                    };
                    values.visit_block(&f.block);
                    if !values.rows.is_empty() {
                        payloads.insert(id.clone(), values.rows);
                    }
                    roots.push((id, types));
                }
                Item::Impl(i) => {
                    if let Type::Path(owner) = i.self_ty.as_ref()
                        && let Some(owner) = self.resolve(module, &path_string(&owner.path))
                    {
                        for member in &i.items {
                            if let ImplItem::Fn(f) = member {
                                let mut types = BTreeSet::new();
                                if let ReturnType::Type(_, t) = &f.sig.output {
                                    response_types(self, module, t, &mut types);
                                }
                                let id = format!("fn::{owner}::{}", f.sig.ident);
                                let mut values = ResponseValues {
                                    source: self,
                                    module,
                                    rows: vec![],
                                };
                                values.visit_block(&f.block);
                                if !values.rows.is_empty() {
                                    payloads.insert(id.clone(), values.rows);
                                }
                                roots.push((id, types));
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        let mut pending = vec![];
        for (caller, types) in roots {
            let Some(function) = graph.nodes.iter().find(|n| n.id == caller).cloned() else {
                continue;
            };
            if let Some(rows) = payloads.remove(&caller) {
                let id = format!("resource::{caller}");
                graph.node(&id,"resource",format!("{} response",function.label),json!({"payloadKeys":rows,"file":function.data["file"],"line":function.data["line"],"serialization":{"format":"json","sourceOnly":true}}));
                graph.edge(&caller, &id, "transforms", "action-to-resource");
            }
            for ty in types {
                if structs.contains_key(&ty) && !self.models.contains_key(&ty) {
                    graph.edge(
                        &caller,
                        &format!("type::{ty}"),
                        "transforms",
                        "action-to-resource",
                    );
                    pending.push(ty);
                }
            }
        }
        let mut seen = BTreeSet::new();
        while let Some(symbol) = pending.pop() {
            if !seen.insert(symbol.clone()) {
                continue;
            }
            let Some((item, module)) = structs.get(&symbol) else {
                continue;
            };
            let id = format!("type::{symbol}");
            let mut rows = vec![];
            let container = settings(&item.attrs);
            for field in &item.fields {
                if custom.contains(&symbol) {
                    break;
                }
                let attrs = settings(&field.attrs);
                if has_cfg(&field.attrs)
                    || attrs.contains_key("skip")
                    || attrs.contains_key("skip_serializing")
                {
                    continue;
                }
                let written = field
                    .ident
                    .as_ref()
                    .map(ToString::to_string)
                    .unwrap_or_else(|| rows.len().to_string());
                let key = attrs.get("rename").cloned().unwrap_or_else(|| {
                    renamed(&written, container.get("rename_all").map(String::as_str))
                });
                let key = if attrs.contains_key("flatten") || container.contains_key("transparent")
                {
                    "...".to_owned()
                } else {
                    key
                };
                let mut row = json!({"key":key,"value":format!("self.{written}"),"type":field.ty.to_token_stream().to_string()});
                if let Some(condition) = attrs.get("skip_serializing_if") {
                    row["conditional"] = json!(condition);
                }
                rows.push(row);
                let mut nested = BTreeSet::new();
                type_symbols(self, module, &field.ty, &mut nested);
                for ty in nested {
                    if ty != symbol && structs.contains_key(&ty) && !self.models.contains_key(&ty) {
                        graph.edge(
                            &id,
                            &format!("type::{ty}"),
                            "transforms",
                            "resource-to-resource",
                        );
                        pending.push(ty);
                    }
                }
            }
            if let Some(n) = graph.nodes.iter_mut().find(|n| n.id == id) {
                n.kind = "resource".into();
                n.data["payloadKeys"] = Value::Array(rows);
                n.data["serialization"] = json!({"format":"json","derive":if custom.contains(&symbol){"custom Serialize implementation"}else{"serde::Serialize"},"attributes":container,"sourceOnly":true,"payloadUnknown":custom.contains(&symbol)});
            }
        }
    }
}
