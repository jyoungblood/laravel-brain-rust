use super::effects::{Metrics, base_path, flow, literal, text, unwrap};
use super::*;
use crate::graph::Graph as BrainGraph;
use crate::incremental::{AnalysisCache, FunctionFacts, TraceFacts};
use serde_json::{Value, json};

#[derive(Clone)]
pub(super) struct Callable {
    pub(super) function: Function,
    pub(super) owner: String,
    pub(super) kind: String,
}
fn name(s: &str) -> &str {
    s.rsplit("::").next().unwrap_or(s)
}
fn attrs(item: &Item) -> &[Attribute] {
    match item {
        Item::Struct(i) => &i.attrs,
        Item::Enum(i) => &i.attrs,
        Item::Trait(i) => &i.attrs,
        Item::Impl(i) => &i.attrs,
        Item::Fn(i) => &i.attrs,
        _ => &[],
    }
}
fn attr_has(attrs: &[Attribute], needle: &str) -> bool {
    attrs
        .iter()
        .any(|a| a.path().segments.last().is_some_and(|s| s.ident == needle))
}
fn command_options(attrs: &[Attribute]) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for attr in attrs.iter().filter(|a| {
        a.path()
            .segments
            .last()
            .is_some_and(|s| s.ident == "command")
    }) {
        let parser = |input: syn::parse::ParseStream<'_>| -> syn::Result<BTreeMap<String, String>> {
            let mut values = BTreeMap::new();
            if input.peek(LitStr) {
                values.insert("name".into(), input.parse::<LitStr>()?.value());
                if !input.is_empty() {
                    input.parse::<Token![,]>()?;
                }
            }
            for meta in syn::punctuated::Punctuated::<Meta, Token![,]>::parse_terminated(input)? {
                if let Meta::NameValue(v) = meta
                    && let Some(value) = literal(&v.value)
                {
                    values.insert(path_string(&v.path), value);
                }
            }
            Ok(values)
        };
        if let Ok(values) = attr.parse_args_with(parser) {
            out.extend(values);
        }
    }
    out
}
fn attr_arg(attrs: &[Attribute], needle: &str) -> Option<String> {
    if needle == "command" {
        command_options(attrs).remove("name")
    } else {
        attrs
            .iter()
            .find(|a| a.path().segments.last().is_some_and(|s| s.ident == needle))
            .and_then(|a| a.parse_args::<LitStr>().ok())
            .map(|s| s.value())
    }
}
fn classify(module: &str, attrs: &[Attribute], ident: &str) -> &'static str {
    if super::delivery::derives(attrs, "Event") {
        "event"
    } else if attr_has(attrs, "command") {
        "command"
    } else if attr_has(attrs, "job")
        || text(&quote::quote!(#(#attrs)*)).contains("Queueable")
        || module.contains("::jobs")
    {
        "job"
    } else if attr_has(attrs, "event")
        || text(&quote::quote!(#(#attrs)*))
            .split(|c: char| !c.is_alphanumeric())
            .any(|s| s == "Event")
        || module.contains("::events")
    {
        "event"
    } else if attr_has(attrs, "listener") {
        "listener"
    } else if module.contains("::middleware") {
        "middleware"
    } else if module.contains("::handlers") || module.contains("::controllers") {
        "action"
    } else if module.contains("::mail") || super::delivery::derives(attrs, "Mailable") {
        "mail"
    } else if module.contains("::notifications") {
        "notification"
    } else if module.contains("::policies") {
        "service"
    } else if module.contains("::providers") || ident.ends_with("Provider") {
        "service_provider"
    } else if attr_has(attrs, "input") || attr_has(attrs, "query") || module.contains("::requests")
    {
        "validation_request"
    } else {
        "service"
    }
}
pub(super) fn fn_id(symbol: &str) -> String {
    format!("fn::{symbol}")
}
fn type_id(symbol: &str, models: &BTreeMap<String, Model>) -> String {
    format!(
        "{}::{symbol}",
        if models.contains_key(symbol) {
            "model"
        } else {
            "type"
        }
    )
}
pub(super) fn resolved(source: &Source, module: &str, path: &str, owner: &str) -> Option<String> {
    if path == "Self" {
        return Some(owner.into());
    }
    if let Some(tail) = path.strip_prefix("Self::") {
        return Some(format!("{owner}::{tail}"));
    }
    source.resolve(module, path)
}
pub(super) fn type_path(ty: &Type) -> Option<String> {
    match ty {
        Type::Path(p) => Some(path_string(&p.path)),
        Type::Reference(r) => type_path(&r.elem),
        Type::TraitObject(t) => t.bounds.iter().find_map(|b| {
            if let TypeParamBound::Trait(t) = b {
                Some(path_string(&t.path))
            } else {
                None
            }
        }),
        _ => None,
    }
}

impl Source {
    pub(crate) fn brain(
        &self,
        raw: &super::super::graph::Graph,
        project: &str,
        at: &str,
        previous: Option<&AnalysisCache>,
    ) -> (BrainGraph, Vec<Value>, AnalysisCache) {
        let mut graph = BrainGraph::new(project, at);
        let mut diagnostics: Vec<_> = raw
            .notices
            .iter()
            .filter(|n| {
                ![
                    "handler_body_not_analyzed",
                    "unresolved_handler",
                    "unresolved_type",
                ]
                .contains(&n.code.as_str())
            })
            .map(|n| serde_json::to_value(n).unwrap())
            .collect();
        let mut functions: BTreeMap<String, Callable> = self
            .functions
            .iter()
            .map(|(s, f)| {
                (
                    s.clone(),
                    Callable {
                        function: f.clone(),
                        owner: f.module.clone(),
                        kind: classify(&f.module, &f.item.attrs, &f.item.sig.ident.to_string())
                            .into(),
                    },
                )
            })
            .collect();
        // Give inline route closures their own body and identity, matching the route collector.
        struct Closures<'a> {
            source: &'a Source,
            function: &'a Function,
            found: Vec<(String, Callable)>,
            schedulers: BTreeSet<String>,
        }
        impl<'ast> Visit<'ast> for Closures<'_> {
            fn visit_expr_method_call(&mut self, c: &'ast ExprMethodCall) {
                if c.method == "with_schedule"
                    && base_path(&c.receiver)
                        .and_then(|p| self.source.resolve(&self.function.module, &p))
                        .is_some_and(|p| {
                            [
                                "laravel::Application::configure",
                                "laravel::foundation::Application::configure",
                            ]
                            .contains(&p.as_str())
                        })
                {
                    for arg in &c.args {
                        if let Expr::Closure(closure) = unwrap(arg) {
                            let old = self.schedulers.clone();
                            if let Some(id) = closure.inputs.first().and_then(bound_identifier) {
                                self.schedulers.insert(id);
                            }
                            self.visit_expr(&closure.body);
                            self.schedulers = old;
                        }
                    }
                    self.visit_expr(&c.receiver);
                    return;
                }
                let scheduled = c.method == "call"
                    && base_path(&c.receiver).is_some_and(|p| self.schedulers.contains(&p));
                if (scheduled
                    || [
                        "get", "post", "put", "patch", "delete", "options", "head", "any", "query",
                        "fallback",
                    ]
                    .contains(&c.method.to_string().as_str()))
                    && let Some(Expr::Closure(closure)) =
                        c.args.iter().nth(if scheduled || c.method == "fallback" {
                            0
                        } else {
                            1
                        })
                {
                    let mut item: ItemFn = syn::parse_quote!(
                        fn closure() {}
                    );
                    item.block = Box::new(match closure.body.as_ref() {
                        Expr::Block(b) => b.block.clone(),
                        Expr::Async(a) => a.block.clone(),
                        e => syn::parse_quote!({ #e }),
                    });
                    for input in &closure.inputs {
                        if let Pat::Type(p) = input {
                            item.sig.inputs.push(FnArg::Typed(p.clone()));
                        }
                    }
                    let loc = location(&self.function.file, c.span());
                    let symbol = format!(
                        "crate::{{{{{}}}}}:{}:{}:{}",
                        if scheduled { "scheduled" } else { "closure" },
                        self.function.file,
                        loc.line,
                        loc.column
                    );
                    self.found.push((
                        symbol,
                        Callable {
                            function: Function {
                                item,
                                module: self.function.module.clone(),
                                file: self.function.file.clone(),
                            },
                            owner: self.function.module.clone(),
                            kind: if scheduled { "service" } else { "action" }.into(),
                        },
                    ));
                }
                syn::visit::visit_expr_method_call(self, c);
            }
        }
        for f in self.functions.values() {
            let mut collector = Closures {
                source: self,
                function: f,
                schedulers: f
                    .item
                    .sig
                    .inputs
                    .iter()
                    .filter_map(|arg| {
                        if let FnArg::Typed(t) = arg {
                            type_path(return_inner(&t.ty))
                                .and_then(|p| self.resolve(&f.module, &p))
                                .filter(|p| p == "laravel::schedule::Schedule")
                                .and_then(|_| bound_identifier(&t.pat))
                        } else {
                            None
                        }
                    })
                    .collect(),
                found: vec![],
            };
            collector.visit_block(&f.item.block);
            functions.extend(collector.found);
        }
        let mut types: BTreeMap<String, (&Item, &str, &str, String)> = BTreeMap::new();
        for (item, module, file) in &self.items {
            if has_cfg(attrs(item)) {
                continue;
            }
            let identity = match item {
                Item::Struct(i) => Some((
                    i.ident.to_string(),
                    classify(module, &i.attrs, &i.ident.to_string()).to_owned(),
                )),
                Item::Enum(i) => Some((i.ident.to_string(), "enum".into())),
                Item::Trait(i) => Some((i.ident.to_string(), "trait".into())),
                _ => None,
            };
            if let Some((ident, kind)) = identity {
                types.insert(format!("{module}::{ident}"), (item, module, file, kind));
            }
        }
        let mut ambiguous_methods = BTreeSet::new();
        for (item, module, file) in &self.items {
            let Item::Impl(i) = item else {
                continue;
            };
            if has_cfg(&i.attrs) {
                continue;
            }
            let Some(owner) = type_path(&i.self_ty).and_then(|p| self.resolve(module, &p)) else {
                continue;
            };
            if attr_has(&i.attrs, "job")
                && let Some(t) = types.get_mut(&owner)
            {
                t.3 = "job".into();
            }
            let implemented = i
                .trait_
                .as_ref()
                .and_then(|(_, p, _)| self.resolve(module, &path_string(p)));
            if let Some(kind) = match implemented.as_deref() {
                Some("laravel::mail::Mailable") => Some("mail"),
                Some("laravel::notification::Notification") => Some("notification"),
                _ => None,
            } && let Some(t) = types.get_mut(&owner)
            {
                t.3 = kind.into();
            }
            if attr_has(&i.attrs, "listener")
                && let Some(t) = types.get_mut(&owner)
            {
                t.3 = "listener".into();
            }
            if self.provider_trait(module, i)
                && let Some(t) = types.get_mut(&owner)
            {
                t.3 = "service_provider".into();
            }
            for member in &i.items {
                if let ImplItem::Fn(f) = member {
                    if has_cfg(&f.attrs) {
                        continue;
                    }
                    let symbol = format!("{owner}::{}", f.sig.ident);
                    // Trait methods with the same name remain ambiguous; do not silently choose one.
                    if ambiguous_methods.contains(&symbol) {
                        continue;
                    }
                    if functions.contains_key(&symbol) {
                        ambiguous_methods.insert(symbol.clone());
                        diagnostics.push(json!({"code":"ambiguous_impl","subject":symbol,"message":"Multiple impl methods share this name; dynamic trait selection is unresolved."}));
                        functions.remove(&symbol);
                        continue;
                    }
                    functions.insert(
                        symbol,
                        Callable {
                            function: Function {
                                item: ItemFn {
                                    attrs: if f.sig.ident == "handle"
                                        && attr_has(&i.attrs, "listener")
                                    {
                                        i.attrs.iter().chain(f.attrs.iter()).cloned().collect()
                                    } else {
                                        f.attrs.clone()
                                    },
                                    vis: f.vis.clone(),
                                    sig: f.sig.clone(),
                                    block: Box::new(f.block.clone()),
                                },
                                module: module.clone(),
                                file: file.clone(),
                            },
                            owner: owner.clone(),
                            kind: types
                                .get(&owner)
                                .map(|t| t.3.clone())
                                .unwrap_or_else(|| "service".into()),
                        },
                    );
                }
            }
        }
        struct Headers;
        impl syn::visit_mut::VisitMut for Headers {
            fn visit_item_fn_mut(&mut self, node: &mut ItemFn) {
                *node.block = syn::parse_quote!({});
            }
            fn visit_impl_item_fn_mut(&mut self, node: &mut ImplItemFn) {
                node.block = syn::parse_quote!({});
            }
            fn visit_trait_item_fn_mut(&mut self, node: &mut TraitItemFn) {
                node.default = None;
            }
        }
        use sha2::{Digest, Sha256};
        let mut env = Sha256::new();
        env.update(env!("BRAIN_ENGINE_HASH"));
        env.update(self.root.to_string_lossy().as_bytes());
        for (file, hash) in &self.files {
            env.update(file.as_bytes());
            if !file.ends_with(".rs") {
                env.update(hash.as_bytes());
            }
        }
        for (item, module, file) in &self.items {
            let mut header = item.clone();
            syn::visit_mut::VisitMut::visit_item_mut(&mut Headers, &mut header);
            env.update(module.as_bytes());
            env.update(file.as_bytes());
            env.update(text(&header));
        }
        for (symbol, c) in &functions {
            env.update(symbol.as_bytes());
            env.update(c.owner.as_bytes());
            env.update(c.kind.as_bytes());
            env.update(text(&c.function.item.sig));
        }
        // Routes/models are rebuilt before reuse: changed entry points invalidate every fact.
        // Locations are rebuilt from current source. Moving a body must not
        // invalidate other files' facts; the changed file is always retraced.
        fn without_positions(value: &mut Value) {
            match value {
                Value::Object(fields) => {
                    if let Some(Value::Object(location)) = fields.get_mut("location") {
                        location.remove("line");
                        location.remove("column");
                    }
                    for field in fields.values_mut() {
                        without_positions(field);
                    }
                }
                Value::Array(items) => {
                    for item in items {
                        without_positions(item);
                    }
                }
                _ => {}
            }
        }
        let mut structural = serde_json::to_value(raw).expect("raw graph serializes");
        without_positions(&mut structural);
        env.update(serde_json::to_vec(&structural).expect("raw graph serializes"));
        let environment = format!("{:x}", env.finalize());
        let previous = previous
            .filter(|p| p.engine == env!("BRAIN_ENGINE_HASH") && p.environment == environment);
        let mut cache = AnalysisCache {
            engine: env!("BRAIN_ENGINE_HASH").into(),
            environment,
            files: self.files.clone(),
            reason: if previous.is_some() {
                "source bodies changed"
            } else {
                "cold cache or structural inputs changed"
            }
            .into(),
            ..Default::default()
        };
        let mut edges_changed = false;
        for (symbol, (item, _module, file, kind)) in &types {
            let actual_kind = if self.models.contains_key(symbol) {
                "model"
            } else {
                kind
            };
            let members:Vec<_>=functions.iter().filter(|(_,f)|&f.owner==symbol).map(|(_,f)| {
                let sig=&f.function.item.sig;
                json!({"name":sig.ident.to_string(),"visibility":if matches!(f.function.item.vis,Visibility::Public(_)){"public"}else{"private"},"params":sig.inputs.iter().filter_map(|a|if let FnArg::Typed(t)=a {Some(json!({"name":text(&t.pat),"type":text(&t.ty)}))}else{None}).collect::<Vec<_>>(),"returnType":match &sig.output {ReturnType::Default=>"()".into(),ReturnType::Type(_,t)=>text(t)},"static":sig.receiver().is_none()})
            }).collect();
            let mut data = json!({"fqcn":symbol,"file":file,"line":item.span().start().line,"methods":members.iter().map(|m|m["name"].clone()).collect::<Vec<_>>(),"members":members,"properties":[],"sourceLanguage":"rust","evidence":"source"});
            if let Item::Struct(s) = item {
                data["properties"] = json!(
                    s.fields
                        .iter()
                        .filter(|f|actual_kind!="event" || matches!(f.vis,Visibility::Public(_)))
                        .filter_map(|f| f.ident.as_ref().map(ToString::to_string))
                        .collect::<Vec<_>>()
                );
            }
            if actual_kind == "validation_request"
                && let Item::Struct(s) = item
            {
                data["validationRules"]=json!(s.fields.iter().filter_map(|f|{let rules=f.attrs.iter().filter(|a|a.path().is_ident("validate")).map(text).collect::<Vec<_>>().join(" ");(!rules.is_empty()).then(||json!({"field":f.ident.as_ref().map(ToString::to_string),"rules":rules}))}).collect::<Vec<_>>());
            }
            let method_count = members.len();
            let total_lines: usize = functions
                .values()
                .filter(|f| &f.owner == symbol)
                .map(|f| {
                    f.function
                        .item
                        .span()
                        .end()
                        .line
                        .saturating_sub(f.function.item.span().start().line)
                        + 1
                })
                .sum();
            data["fatClass"] = json!(total_lines > 300 || method_count > 10);
            data["classMetrics"] = json!({"totalLines":total_lines,"methodCount":method_count});
            if actual_kind == "job" {
                let mut job = json!({"queued":true,"tries":null,"timeout":null,"backoff":null,"maxExceptions":null,"unique":false,"uniqueUntilProcessing":false,"uniqueFor":null,"encrypted":false,"afterCommit":true,"batchable":false,"middleware":[],"dynamic":[]});
                for (item, modu, _) in &self.items {
                    if let Item::Impl(i) = item
                        && type_path(&i.self_ty)
                            .and_then(|p| self.resolve(modu, &p))
                            .as_ref()
                            == Some(symbol)
                    {
                        for member in &i.items {
                            if let ImplItem::Fn(f) = member
                                && f.sig.ident == "middleware"
                            {
                                let mut paths = SignaturePaths(vec![]);
                                paths.visit_return_type(&f.sig.output);
                                let names: Vec<_> = paths
                                    .0
                                    .iter()
                                    .filter_map(|p| self.resolve(modu, &path_string(&p.path)))
                                    .filter(|p| {
                                        self.other_types.contains(p)
                                            || self.functions.contains_key(p)
                                    })
                                    .collect();
                                job["middleware"] = json!(names);
                            }
                        }
                        for attr in &i.attrs {
                            if attr
                                .path()
                                .segments
                                .last()
                                .is_some_and(|s| s.ident == "job")
                            {
                                let _ = attr.parse_nested_meta(|meta| {
                                    let key = path_string(&meta.path);
                                    if meta.input.peek(Token![=]) {
                                        let val: Expr = meta.value()?.parse()?;
                                        let value = super::metadata::constant(&val);
                                        if value.is_null() {
                                            job["dynamic"].as_array_mut().unwrap().push(json!(key));
                                        }
                                        let camel = match key.as_str() {
                                            "after_commit" => "afterCommit",
                                            "max_exceptions" | "max_errors" => "maxExceptions",
                                            "unique_for" => {
                                                job["unique"] = json!(true);
                                                "uniqueFor"
                                            }
                                            x => x,
                                        };
                                        job[camel] = value;
                                    } else {
                                        job[&key] = json!(true);
                                    }
                                    Ok(())
                                });
                            }
                        }
                    }
                }
                data["job"] = job.clone();
                for (key, value) in job.as_object().unwrap() {
                    data[key] = value.clone();
                }
            }
            if actual_kind == "mail" && super::delivery::derives(attrs(item), "Mailable") {
                data["mail"] = super::delivery::mailable(item);
            }
            if actual_kind == "notification" {
                let mut channels = vec![];
                let mut dynamic = false;
                for (candidate, module, _) in &self.items {
                    if let Item::Impl(i) = candidate
                        && type_path(&i.self_ty)
                            .and_then(|p| self.resolve(module, &p))
                            .as_deref()
                            == Some(symbol)
                    {
                        for member in &i.items {
                            match member {
                                ImplItem::Type(t) if t.ident == "Channels" => {
                                    let mut paths = SignaturePaths(vec![]);
                                    paths.visit_type(&t.ty);
                                    channels.extend(paths.0.iter().filter_map(|p| {
                                        self.resolve(module, &path_string(&p.path))
                                    }));
                                }
                                ImplItem::Fn(f) if f.sig.ident == "channels" => dynamic = true,
                                _ => {}
                            }
                        }
                    }
                }
                data["notification"] = json!({"channels":channels,"conditionalSelection":dynamic,"evidence":"declared channel types; delivery depends on runtime selection"});
            }
            if actual_kind == "event" {
                data["listenerCount"] = json!(0);
                data["orphan"] = json!(true);
                data["deferred"] =
                    json!(!super::metadata::flag(attrs(item), "event", "at_dispatch"));
                data["broadcast"] = json!(false);
            }
            if actual_kind == "model"
                && let Some(raw_node) = raw.nodes.iter().find(|n| n.symbol.as_ref() == Some(symbol))
            {
                let table = raw_node
                    .table
                    .as_ref()
                    .map(|t| t.value.clone())
                    .unwrap_or_default();
                let fields: Vec<_> = raw_node
                    .fields
                    .iter()
                    .filter(|f| f.relationship.is_none())
                    .map(|f| json!({"name":f.name,"type":f.rust_type}))
                    .collect();
                let relationships:Vec<_>=raw.edges.iter().filter(|e|e.from==raw_node.id && e.field.is_some()).map(|e|json!({"type":camel_relation(&e.kind),"related":e.to.trim_start_matches("model:"),"method":e.field})).collect();
                data["table"] = json!(table);
                data["fields"] = json!(fields);
                data["relationships"] = json!(relationships);
                data["erd"] = json!({"table":table,"primaryKey":"id","keyType":"unknown","incrementing":false,"timestamps":raw_node.fields.iter().any(|f|f.name=="created_at"),"softDeletes":raw_node.fields.iter().any(|f|f.name=="deleted_at"),"fillable":fields.iter().filter_map(|f|f["name"].as_str()).collect::<Vec<_>>(),"guarded":[],"casts":{},"dates":[],"appends":[],"accessors":[],"relationships":relationships});
                if let Some(model) = self.models.get(symbol) {
                    let options = model
                        .item
                        .attrs
                        .iter()
                        .find(|a| self.is_model_attr(&model.module, a))
                        .and_then(|a| pairs(a).ok())
                        .unwrap_or_default();
                    data["erd"]["morphAlias"] = json!(
                        options
                            .get("morph")
                            .cloned()
                            .unwrap_or_else(|| snake(name(symbol)))
                    );
                    data["morphAlias"] = data["erd"]["morphAlias"].clone();
                    data["erd"]["morphAliasMissing"] = json!(false);
                    let key = model
                        .item
                        .fields
                        .iter()
                        .find(|f| f.attrs.iter().any(|a| a.path().is_ident("key")))
                        .or_else(|| {
                            model
                                .item
                                .fields
                                .iter()
                                .find(|f| f.ident.as_ref().is_some_and(|i| i == "id"))
                        });
                    if let Some(key) = key {
                        let ty = text(&key.ty);
                        data["erd"]["primaryKey"] =
                            json!(key.ident.as_ref().map(ToString::to_string));
                        data["erd"]["keyType"] = json!(ty);
                        data["erd"]["incrementing"] = json!(
                            [
                                "i8", "i16", "i32", "i64", "i128", "u8", "u16", "u32", "u64",
                                "u128"
                            ]
                            .contains(&ty.as_str())
                        );
                    }
                }
                data["schemaSource"] = json!(
                    "Rust fields only; live database metadata is unavailable until a catalogue is supplied."
                );
            }
            graph.node(
                type_id(symbol, &self.models),
                actual_kind,
                name(symbol),
                data,
            );
        }
        // Rust modules play the organizing role of PHP controller/service classes.
        let owners: BTreeSet<_> = functions
            .values()
            .filter(|f| !types.contains_key(&f.owner))
            .map(|f| f.owner.clone())
            .collect();
        for owner in &owners {
            let members:Vec<_>=functions.iter().filter(|(_,f)|&f.owner==owner).map(|(_,f)|json!({"name":f.function.item.sig.ident.to_string(),"visibility":if matches!(f.function.item.vis,Visibility::Public(_)){"public"}else{"private"},"params":[],"returnType":text(&f.function.item.sig.output)})).collect();
            let fs: Vec<_> = functions.values().filter(|f| &f.owner == owner).collect();
            let total: usize = fs
                .iter()
                .map(|f| {
                    f.function
                        .item
                        .span()
                        .end()
                        .line
                        .saturating_sub(f.function.item.span().start().line)
                        + 1
                })
                .sum();
            graph.node(format!("module::{owner}"),if owner.contains("::handlers") || owner.contains("::controllers"){"controller"}else{"service"},name(owner),json!({"fqcn":owner,"file":fs.first().map(|f|f.function.file.as_str()),"methods":members.iter().map(|m|m["name"].clone()).collect::<Vec<_>>(),"members":members,"fatClass":total>300||members.len()>10,"classMetrics":{"totalLines":total,"methodCount":members.len()}}));
        }
        for (symbol, callable) in &functions {
            let f = &callable.function;
            let file_hash = self.files.get(&f.file).cloned().unwrap_or_default();
            let cached = previous
                .and_then(|p| p.functions.get(symbol))
                // Request defaults can originate in another function's body. On
                // changed scans, re-evaluate HTTP callers even if their file did not change.
                .filter(|p| p.file_hash == file_hash && p.trace.http.is_empty());
            let data = if let Some(facts) = cached {
                cache.reused += 1;
                cache.functions.insert(symbol.clone(), facts.clone());
                facts.data.clone()
            } else {
                cache.analyzed += 1;
                let expanded = super::effects::expanded_block(self, &f.module, &f.item.block);
                let mut metrics = Metrics::default();
                metrics.visit_block(&expanded);
                let lines = f
                    .item
                    .span()
                    .end()
                    .line
                    .saturating_sub(f.item.span().start().line)
                    + 1;
                let mut data = json!({"fqcn":callable.owner,"symbol":symbol,"method":f.item.sig.ident.to_string(),"file":f.file,"line":f.item.sig.span().start().line,"startLine":f.item.span().start().line,"endLine":f.item.span().end().line,"flowSteps":flow(&expanded),"metrics":{"lineCount":lines,"cyclomaticComplexity":metrics.branches+1,"statementCount":metrics.statements,"paramCount":f.item.sig.inputs.len()},"fatMethod":lines>50||metrics.branches+1>10,"visibility":if matches!(f.item.vis,Visibility::Public(_)){"public"}else{"private"},"dbQueries":[],"cacheOps":[],"httpCalls":[],"sourceLanguage":"rust"});
                if callable.kind == "listener" {
                    data["listener"] = json!({"queued":super::metadata::flag(&f.item.attrs,"listener","queued"),"deferred":!super::metadata::flag(&f.item.attrs,"listener","at_dispatch")});
                }
                if callable.kind == "command" {
                    data["description"] = json!(
                        command_options(&f.item.attrs)
                            .get("about")
                            .cloned()
                            .unwrap_or_default()
                    );
                    data["signature"] = json!(
                        attr_arg(&f.item.attrs, "command").unwrap_or_else(|| name(symbol).into())
                    );
                }
                cache.functions.insert(
                    symbol.clone(),
                    FunctionFacts {
                        file_hash,
                        data: data.clone(),
                        ..Default::default()
                    },
                );
                data
            };
            graph.node(
                fn_id(symbol),
                &callable.kind,
                format!("{}::{}", name(&callable.owner), f.item.sig.ident),
                data,
            );
            let owner_id = if types.contains_key(&callable.owner) {
                type_id(&callable.owner, &self.models)
            } else {
                format!("module::{}", callable.owner)
            };
            graph.edge(
                &owner_id,
                &fn_id(symbol),
                "declares",
                if callable.kind == "action" {
                    "controller-to-action"
                } else {
                    "declares"
                },
            );
            if (callable.kind == "mail" && f.item.sig.ident == "build")
                || (callable.kind == "notification"
                    && ["channels", "mail", "sms", "database", "broadcast"]
                        .contains(&f.item.sig.ident.to_string().as_str()))
            {
                graph.edge(&owner_id, &fn_id(symbol), "builds delivery", "calls");
            }
            if ["job", "listener", "command"].contains(&callable.kind.as_str())
                && f.item.sig.ident == "handle"
            {
                graph.edge(&owner_id, &fn_id(symbol), "handle", "calls");
            }
        }
        for node in &raw.nodes {
            if let Some(route) = &node.route {
                let method = route
                    .methods
                    .iter()
                    .filter(|m| m.as_str() != "HEAD" || route.methods.len() == 1)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("|");
                let id = format!(
                    "route::{method}::{}{}",
                    route
                        .domain
                        .as_ref()
                        .map(|s| format!("{s}::"))
                        .unwrap_or_default(),
                    route.uri
                );
                let symbol =
                    route
                        .handler
                        .replacen(&format!("{}::", self.crate_name), "crate::", 1);
                let target = if symbol.starts_with("builtin::") {
                    symbol.clone()
                } else {
                    fn_id(&symbol)
                };
                let security = json!({});
                graph.node(&id,"route",format!("{method} {}",route.uri),json!({"method":method,"uri":route.uri,"middleware":route.middleware,"domain":route.domain,"handler":symbol,"file":node.location.as_ref().map(|l|l.file.as_str()),"line":node.location.as_ref().map(|l|l.line),"security":security,"sourceDeclaration":true}));
                if symbol.starts_with("builtin::") {
                    graph.node(&target,if symbol.starts_with("builtin::view")||symbol.starts_with("builtin::inertia"){"view"}else{"action"},symbol.strip_prefix("builtin::").unwrap(),json!({"builtin":true,"file":node.location.as_ref().map(|l|l.file.as_str()),"line":node.location.as_ref().map(|l|l.line)}));
                }
                if !graph.nodes.iter().any(|n| n.id == target) {
                    graph.node(&target,"action",if symbol.contains("{{closure}}") {"Closure"}else{name(&symbol)},json!({"symbol":symbol,"unresolved":true,"file":node.location.as_ref().map(|l|l.file.as_str()),"line":node.location.as_ref().map(|l|l.line)}));
                }
                graph.edge(&id, &target, "handles", "route-to-action");
                for middleware in &route.middleware {
                    let mid = if functions.contains_key(middleware) {
                        fn_id(middleware)
                    } else {
                        let mid = format!("middleware::{middleware}");
                        graph.node(
                            &mid,
                            "middleware",
                            name(middleware),
                            json!({"fqcn":middleware}),
                        );
                        mid
                    };
                    graph.edge(&id, &mid, "guarded by", "route-to-middleware");
                }
            }
        }
        for edge in &raw.edges {
            if edge.field.is_some() {
                graph.edge(
                    &format!("model::{}", edge.from.trim_start_matches("model:")),
                    &format!("model::{}", edge.to.trim_start_matches("model:")),
                    camel_relation(&edge.kind),
                    "model-relationship",
                );
            }
        }
        for (symbol, callable) in &functions {
            let cached = previous.and_then(|p| p.functions.get(symbol)).filter(|p| {
                p.file_hash == cache.functions[symbol].file_hash && p.trace.http.is_empty()
            });
            if let Some(facts) = cached {
                facts.trace.apply(symbol, &mut graph, &mut diagnostics);
                continue;
            }
            let mut trace_graph = BrainGraph::new(project, at);
            let mut trace_diagnostics = vec![];
            let mut visitor = Trace {
                source: self,
                functions: &functions,
                types: &types,
                callable,
                symbol,
                graph: &graph,
                output: &mut trace_graph,
                diagnostics: &mut trace_diagnostics,
                locals: vec![BTreeMap::new()],
                imports: vec![],
                strings: vec![],
                queries: vec![],
                cache: vec![],
                http: vec![],
                http_seen: BTreeSet::new(),
                http_bindings: vec![],
                flow_effects: vec![],
                loop_depth: 0,
                macro_depth: 0,
                n1: false,
                regions: vec![],
                region_members: BTreeMap::new(),
            };
            for input in &callable.function.item.sig.inputs {
                if let FnArg::Typed(t) = input {
                    if let Some(p) = bound_identifier(&t.pat)
                        && let Some(ty) = type_path(return_inner(&t.ty)).and_then(|p| {
                            resolved(self, &callable.function.module, &p, &callable.owner)
                        })
                    {
                        let raw = type_path(return_inner(&t.ty)).unwrap_or_default();
                        let bound = callable
                            .function
                            .item
                            .sig
                            .generics
                            .type_params()
                            .find(|param| param.ident == raw)
                            .and_then(|param| {
                                param.bounds.iter().find_map(|b| {
                                    if let TypeParamBound::Trait(t) = b {
                                        self.resolve(
                                            &callable.function.module,
                                            &path_string(&t.path),
                                        )
                                    } else {
                                        None
                                    }
                                })
                            });
                        visitor.locals[0].insert(p, bound.unwrap_or(ty));
                    }
                } else {
                    visitor.locals[0].insert("self".into(), callable.owner.clone());
                }
            }
            visitor.visit_block(&callable.function.item.block);
            let mut trace = visitor.finish();
            trace.nodes = trace_graph.nodes;
            trace.edges = trace_graph.edges;
            trace.diagnostics = trace_diagnostics;
            if let Some(old) = previous.and_then(|p| p.functions.get(symbol)) {
                edges_changed |= old.trace.edges != trace.edges;
            }
            trace.apply(symbol, &mut graph, &mut diagnostics);
            cache.functions.get_mut(symbol).unwrap().trace = trace;
        }
        if edges_changed {
            let (graph, diagnostics, mut full) = self.brain(raw, project, at, None);
            full.reason = "call graph changed".into();
            return (graph, diagnostics, full);
        }
        self.add_container(&functions, &mut graph, &mut diagnostics);
        self.add_schedules(&functions, &mut graph);
        self.add_channels_and_policies(&functions, &mut graph);
        // Conventional policies and listener typed-event subscriptions are source facts, not runtime promises.
        let subscriptions: Vec<_> = functions
            .iter()
            .filter(|(_, c)| c.kind == "listener" && attr_has(&c.function.item.attrs, "listener"))
            .flat_map(|(symbol, c)| {
                let types = &types;
                c.function.item.sig.inputs.iter().filter_map(move |a| {
                    let FnArg::Typed(t) = a else {
                        return None;
                    };
                    let ty = type_path(return_inner(&t.ty))
                        .and_then(|p| self.resolve(&c.function.module, &p))?;
                    types
                        .get(&ty)
                        .filter(|t| t.3 == "event")
                        .map(|_| (ty, symbol.clone()))
                })
            })
            .collect();
        for (symbol, c) in &functions {
            let mut signature = SignaturePaths(vec![]);
            signature.visit_signature(&c.function.item.sig);
            for path in signature.0 {
                if let Some(model) =
                    resolved(self, &c.function.module, &path_string(&path.path), &c.owner).filter(
                        |s| {
                            self.models.contains_key(s)
                                || types.get(s).is_some_and(|t| t.3 == "validation_request")
                        },
                    )
                {
                    let validation = types
                        .get(&model)
                        .is_some_and(|t| t.3 == "validation_request");
                    graph.edge(
                        &fn_id(symbol),
                        &type_id(&model, &self.models),
                        if validation {
                            "validates"
                        } else {
                            "type reference"
                        },
                        if validation {
                            "action-to-form-request"
                        } else {
                            "uses"
                        },
                    );
                    if graph
                        .nodes
                        .iter()
                        .any(|n| n.id == fn_id(symbol) && n.kind == "listener")
                        && !validation
                    {
                        graph.edge(
                            &type_id(&model, &self.models),
                            &fn_id(symbol),
                            "observed by",
                            "model-to-observer",
                        );
                    }
                }
            }
        }
        for (event, listener) in subscriptions {
            graph.edge(
                &type_id(&event, &self.models),
                &fn_id(&listener),
                "handled by",
                "event-to-listener",
            );
        }
        for (symbol, c) in functions
            .iter()
            .filter(|(symbol, _)| {
                graph
                    .nodes
                    .iter()
                    .any(|n| n.id == fn_id(symbol) && n.kind == "listener")
            })
            .collect::<Vec<_>>()
        {
            for arg in &c.function.item.sig.inputs {
                let FnArg::Typed(t) = arg else {
                    continue;
                };
                let Type::Path(path) = return_inner(&t.ty) else {
                    continue;
                };
                let Some(event) = self.resolve(&c.function.module, &path_string(&path.path)) else {
                    continue;
                };
                if ![
                    "laravel::model::Created",
                    "laravel::model::Updated",
                    "laravel::model::Deleted",
                ]
                .contains(&event.as_str())
                {
                    continue;
                }
                let Some(model) = first_type(&path.path)
                    .and_then(type_path)
                    .and_then(|p| resolved(self, &c.function.module, &p, &c.owner))
                    .filter(|m| self.models.contains_key(m))
                else {
                    continue;
                };
                let fqcn = format!("{event}<{model}>");
                let eid = format!("type::{fqcn}");
                graph.node(&eid,"event",format!("{}<{}>",name(&event),name(&model)),json!({"fqcn":fqcn,"properties":["model"],"framework":true,"deferred":true,"broadcast":false,"sourceLanguage":"rust"}));
                graph.edge(
                    &type_id(&model, &self.models),
                    &eid,
                    "fires",
                    "model-to-event",
                );
                graph.edge(&eid, &fn_id(symbol), "handled by", "event-to-listener");
            }
        }
        let listener_ids: BTreeSet<_> = graph
            .nodes
            .iter()
            .filter(|n| n.kind == "listener")
            .map(|n| n.id.clone())
            .collect();
        let event_ids: BTreeSet<_> = graph
            .nodes
            .iter()
            .filter(|n| n.kind == "event")
            .map(|n| n.id.clone())
            .collect();
        let fired: Vec<_> = graph
            .edges
            .iter()
            .filter(|e| {
                e.kind == "dispatches"
                    && listener_ids.contains(&e.source)
                    && event_ids.contains(&e.target)
            })
            .map(|e| (e.source.clone(), e.target.clone()))
            .collect();
        graph.edges.retain(|e| {
            !(e.kind == "dispatches"
                && listener_ids.contains(&e.source)
                && event_ids.contains(&e.target))
        });
        for (source, target) in fired {
            graph.edge(&source, &target, "dispatches", "listener-to-event");
        }
        let event_counts: BTreeMap<_, _> = graph
            .nodes
            .iter()
            .filter(|n| n.kind == "event")
            .map(|n| {
                (
                    n.id.clone(),
                    graph
                        .edges
                        .iter()
                        .filter(|e| e.source == n.id && e.kind == "event-to-listener")
                        .count(),
                )
            })
            .collect();
        let graph_event_observable: BTreeMap<_, _> = graph
            .nodes
            .iter()
            .filter(|n| n.kind == "event")
            .map(|event| {
                let early = graph
                    .edges
                    .iter()
                    .filter(|e| e.source == event.id && e.kind == "event-to-listener")
                    .any(|e| {
                        graph.nodes.iter().any(|listener| {
                            listener.id == e.target
                                && listener.data["listener"]["queued"] != true
                                && (event.data["deferred"] == false
                                    || listener.data["listener"]["deferred"] == false)
                        })
                    });
                (event.id.clone(), early)
            })
            .collect();
        for node in &mut graph.nodes {
            if let Some(count) = event_counts.get(&node.id) {
                node.data["listenerCount"] = json!(count);
                node.data["orphan"] = json!(*count == 0);
                node.data["event"] = json!({"fqcn":node.data["fqcn"],"file":node.data["file"],"deferred":node.data["deferred"],"broadcast":node.data["broadcast"].is_object(),"properties":node.data["properties"],"listenerCount":count,"orphan":*count==0,"observableBeforeCommit":graph_event_observable.get(&node.id).copied().unwrap_or(false)});
            }
        }
        let mail_views: Vec<_> = graph
            .nodes
            .iter()
            .filter_map(|n| {
                n.data["mail"]["view"]
                    .as_str()
                    .map(|v| (n.id.clone(), v.to_owned()))
            })
            .collect();
        for (owner, view) in mail_views {
            let id = format!("view::template::{view}");
            let file = super::views::file_for(&view);
            graph.node(&id,"view",&view,json!({"view":view,"engine":"template","file":file,"members":[],"sourceLanguage":"html"}));
            graph.edge(&owner, &id, "renders", "mail-to-view");
        }
        super::views::analyze(self, &mut graph, &mut diagnostics);
        super::brain_security::analyze(self, &functions, &mut graph, &mut diagnostics);
        graph.normalize();
        self.add_policies(&mut graph);
        self.add_validation_rules(&mut graph);
        self.add_resources(&mut graph);
        self.add_actions(&mut graph);
        let invoked: BTreeSet<_> = graph
            .edges
            .iter()
            .filter(|e| {
                [
                    "calls",
                    "callback",
                    "route-to-action",
                    "event-to-listener",
                    "schedule-to-command",
                    "schedule-to-closure",
                    "channel-to-handler",
                ]
                .contains(&e.kind.as_str())
            })
            .map(|e| e.target.clone())
            .collect();
        for node in &mut graph.nodes {
            let owner = node.data["fqcn"].as_str().unwrap_or_default().to_owned();
            if let Some(members) = node.data["members"].as_array_mut() {
                for member in members {
                    let method = member["name"].as_str().unwrap_or_default();
                    member["invoked"] =
                        json!(invoked.contains(&fn_id(&format!("{owner}::{method}"))));
                }
            }
        }
        (graph, diagnostics, cache)
    }

    fn add_channels_and_policies(
        &self,
        functions: &BTreeMap<String, Callable>,
        graph: &mut BrainGraph,
    ) {
        let manifest = fs::read_to_string(self.root.join("Cargo.toml"))
            .ok()
            .and_then(|s| toml::from_str::<toml::Value>(&s).ok());
        let registrars = manifest
            .as_ref()
            .and_then(|m| m.get("package"))
            .and_then(|m| m.get("metadata"))
            .and_then(|m| m.get("laravel-brain"))
            .and_then(|m| m.get("channels"))
            .and_then(|m| m.get("registrars"))
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        for c in functions.values() {
            let channel_args: Vec<_> = c
                .function
                .item
                .sig
                .inputs
                .iter()
                .filter_map(|a| {
                    let FnArg::Typed(t) = a else {
                        return None;
                    };
                    let Type::Reference(r) = t.ty.as_ref() else {
                        return None;
                    };
                    let Type::Path(p) = r.elem.as_ref() else {
                        return None;
                    };
                    let resolved = self.resolve(&c.function.module, &path_string(&p.path))?;
                    if resolved != "laravel::broadcast::Channels"
                        && !registrars
                            .iter()
                            .any(|r| r == &resolved || r == name(&resolved))
                    {
                        return None;
                    }
                    let Pat::Ident(i) = t.pat.as_ref() else {
                        return None;
                    };
                    Some(i.ident.to_string())
                })
                .collect();
            for arg in channel_args {
                struct Channels<'a> {
                    source: &'a Source,
                    c: &'a Callable,
                    arg: String,
                    graph: &'a mut BrainGraph,
                }
                impl<'ast> Visit<'ast> for Channels<'_> {
                    fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
                        if base_path(&call.receiver).as_ref() == Some(&self.arg)
                            && ["private", "presence", "public"]
                                .contains(&call.method.to_string().as_str())
                            && let Some(channel) = call.args.first().and_then(literal)
                        {
                            let id = format!("channel::{channel}");
                            self.graph.node(&id,"channel",&channel,json!({"name":channel,"kind":call.method.to_string(),"file":self.c.function.file,"line":call.span().start().line}));
                            if let Some(Expr::Path(p)) = call.args.iter().nth(1)
                                && let Some(symbol) = self
                                    .source
                                    .resolve(&self.c.function.module, &path_string(&p.path))
                            {
                                let target = fn_id(&symbol);
                                if self.graph.nodes.iter().any(|n| n.id == target) {
                                    self.graph.edge(
                                        &id,
                                        &target,
                                        "authorizes",
                                        "channel-to-handler",
                                    );
                                }
                            }
                        }
                        syn::visit::visit_expr_method_call(self, call);
                    }
                }
                Channels {
                    source: self,
                    c,
                    arg,
                    graph,
                }
                .visit_block(&c.function.item.block);
            }
        }
        for (item, module, _) in &self.items {
            let Item::Struct(s) = item else {
                continue;
            };
            let symbol = format!("{module}::{}", s.ident);
            let eid = type_id(&symbol, &self.models);
            let mut channels = vec![];
            let mut alias = None;
            let mut immediate = false;
            let mut custom = false;
            let mut conditional = false;
            for attr in &s.attrs {
                if attr.path().is_ident("event") {
                    let _ = attr.parse_nested_meta(|m| {
                        if m.path.is_ident("broadcast") && m.input.peek(syn::token::Paren) {
                            m.parse_nested_meta(|b| {
                                let kind = path_string(&b.path);
                                if kind == "immediately" {
                                    immediate = true;
                                    return Ok(());
                                }
                                let value: LitStr = b.value()?.parse()?;
                                if kind == "name" {
                                    alias = Some(value.value());
                                } else if ["public", "private", "presence"].contains(&kind.as_str())
                                {
                                    channels.push((kind, value.value(), false));
                                }
                                Ok(())
                            })?;
                        }
                        Ok(())
                    });
                }
            }
            for (candidate, impl_module, _) in &self.items {
                let Item::Impl(i) = candidate else {
                    continue;
                };
                if type_path(&i.self_ty)
                    .and_then(|p| self.resolve(impl_module, &p))
                    .as_deref()
                    != Some(&symbol)
                    || i.trait_
                        .as_ref()
                        .and_then(|(_, p, _)| self.resolve(impl_module, &path_string(p)))
                        .as_deref()
                        != Some("laravel::broadcast::Broadcast")
                {
                    continue;
                }
                for member in &i.items {
                    let ImplItem::Fn(f) = member else {
                        continue;
                    };
                    match f.sig.ident.to_string().as_str() {
                        "broadcast_with" => custom = true,
                        "broadcast_when" => conditional = true,
                        "broadcast_as" => {
                            alias = f.block.stmts.last().and_then(|s| {
                                if let Stmt::Expr(e, _) = s {
                                    literal(unwrap(e))
                                } else {
                                    None
                                }
                            });
                        }
                        "broadcast_on" => {
                            struct C<'a> {
                                source: &'a Source,
                                module: &'a str,
                                channels: &'a mut Vec<(String, String, bool)>,
                            }
                            impl<'ast> Visit<'ast> for C<'_> {
                                fn visit_macro(&mut self, m: &'ast Macro) {
                                    if m.path.is_ident("vec")&&let Ok(args)=m.parse_body_with(syn::punctuated::Punctuated::<Expr,Token![,]>::parse_terminated){for e in &args{self.visit_expr(e);}}
                                }
                                fn visit_expr_call(&mut self, c: &'ast ExprCall) {
                                    if let Some(path) = base_path(&c.func)
                                        .and_then(|p| self.source.resolve(self.module, &p))
                                        && let Some(kind) =
                                            path.strip_prefix("laravel::broadcast::Channel::")
                                        && ["public", "private", "presence"].contains(&kind)
                                    {
                                        let (name, computed) = c
                                            .args
                                            .first()
                                            .map(broadcast_pattern)
                                            .unwrap_or_else(|| ("".into(), true));
                                        self.channels.push((kind.into(), name, computed));
                                    }
                                    syn::visit::visit_expr_call(self, c);
                                }
                            }
                            C {
                                source: self,
                                module: impl_module,
                                channels: &mut channels,
                            }
                            .visit_block(&f.block);
                        }
                        _ => {}
                    }
                }
            }
            if !channels.is_empty() {
                let mut payload = vec![];
                for (kind, channel, unknown) in channels {
                    let segments = channel.split('.').collect::<Vec<_>>();
                    let placeholder = |s: &str| s.starts_with('{') && s.ends_with('}');
                    let computed = unknown || segments.iter().all(|s| placeholder(s));
                    let matched = graph
                        .nodes
                        .iter()
                        .filter(|n| n.kind == "channel" && n.data["kind"] == kind && !computed)
                        .filter(|n| {
                            n.data["name"].as_str().is_some_and(|name| {
                                let parts = name.split('.').collect::<Vec<_>>();
                                parts.len() == segments.len()
                                    && parts.iter().zip(&segments).all(|(a, b)| {
                                        if placeholder(a) || placeholder(b) {
                                            placeholder(a) && placeholder(b)
                                        } else {
                                            a == b
                                        }
                                    })
                            })
                        })
                        .map(|n| n.id.clone())
                        .collect::<Vec<_>>();
                    for cid in &matched {
                        graph.edge(&eid, cid, "broadcasts", "event-to-channel");
                    }
                    payload.push(json!({"name":channel,"kind":kind,"computed":computed,"declared":!matched.is_empty()}));
                }
                if let Some(node) = graph.nodes.iter_mut().find(|n| n.id == eid) {
                    node.data["broadcast"] = json!({"queued":!immediate,"alias":alias,"customPayload":custom,"conditional":conditional,"queue":null,"channels":payload});
                }
            }
        }
    }

    fn add_schedules(&self, functions: &BTreeMap<String, Callable>, graph: &mut BrainGraph) {
        struct Schedules<'a> {
            source: &'a Source,
            function: &'a Function,
            graph: &'a mut BrainGraph,
            functions: &'a BTreeMap<String, Callable>,
            receivers: BTreeSet<String>,
        }
        impl<'ast> Visit<'ast> for Schedules<'_> {
            fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
                if call.method == "with_schedule"
                    && base_path(&call.receiver)
                        .and_then(|p| self.source.resolve(&self.function.module, &p))
                        .is_some_and(|p| {
                            [
                                "laravel::Application::configure",
                                "laravel::foundation::Application::configure",
                            ]
                            .contains(&p.as_str())
                        })
                {
                    for arg in &call.args {
                        if let Expr::Closure(closure) = unwrap(arg) {
                            let old = self.receivers.clone();
                            if let Some(first) = closure.inputs.first().and_then(bound_identifier) {
                                self.receivers.insert(first);
                            }
                            self.visit_expr(&closure.body);
                            self.receivers = old;
                        }
                    }
                    self.visit_expr(&call.receiver);
                    return;
                }
                syn::visit::visit_expr_method_call(self, call);
            }
            fn visit_stmt(&mut self, stmt: &'ast Stmt) {
                if let Stmt::Expr(expr, _) = stmt {
                    let mut chain = vec![];
                    let mut e = unwrap(expr);
                    while let Expr::MethodCall(c) = e {
                        chain.push(c);
                        e = unwrap(&c.receiver);
                    }
                    chain.reverse();
                    if let Some(root) = chain.first().filter(|c| {
                        ["command", "job", "call"].contains(&c.method.to_string().as_str())
                    }) && base_path(e).is_some_and(|r| self.receivers.contains(&r))
                    {
                        let arg = root.args.first();
                        let target = arg
                            .map(|a| {
                                if root.method == "job" {
                                    let raw = match unwrap(a) {
                                        Expr::Struct(v) => path_string(&v.path),
                                        Expr::Call(c) => base_path(&c.func).unwrap_or_default(),
                                        Expr::Path(p) => path_string(&p.path),
                                        _ => String::new(),
                                    };
                                    self.source
                                        .resolve(&self.function.module, &raw)
                                        .unwrap_or_else(|| text(a))
                                } else if matches!(unwrap(a), Expr::Closure(_)) {
                                    "Closure".into()
                                } else {
                                    literal(a).unwrap_or_else(|| text(a))
                                }
                            })
                            .unwrap_or_default();
                        let modifiers: Vec<_> = chain
                            .iter()
                            .filter(|c| {
                                [
                                    "without_overlapping",
                                    "without_overlapping_for",
                                    "on_one_runner",
                                    "blocking",
                                    "even_in_maintenance_mode",
                                    "when",
                                    "skip",
                                    "environments",
                                ]
                                .contains(&c.method.to_string().as_str())
                            })
                            .map(|c| c.method.to_string())
                            .collect();
                        let frequency = chain.iter().find(|c| {
                            let n = c.method.to_string();
                            n.starts_with("every_")
                                || n.starts_with("daily")
                                || n.starts_with("weekly")
                                || n.starts_with("monthly")
                                || n.starts_with("yearly")
                                || ["cron", "hourly", "hourly_at", "twice_daily", "at"]
                                    .contains(&n.as_str())
                        });
                        let frequency_name = frequency
                            .map(|c| c.method.to_string())
                            .unwrap_or_else(|| "every_minute".into());
                        let arguments = frequency
                            .map(|c| {
                                c.args
                                    .iter()
                                    .map(|a| literal(a).unwrap_or_else(|| text(a)))
                                    .collect::<Vec<_>>()
                            })
                            .unwrap_or_default();
                        let cadence = if frequency_name == "cron" {
                            arguments.join(", ")
                        } else if arguments.is_empty() {
                            frequency_name.clone()
                        } else {
                            format!("{} {}", frequency_name, arguments.join(", "))
                        };
                        let timezone = chain
                            .iter()
                            .find(|c| c.method == "timezone")
                            .and_then(|c| c.args.first())
                            .and_then(literal)
                            .unwrap_or_default();
                        let closure = arg.and_then(|a| {
                            if let Expr::Closure(c) = unwrap(a) {
                                Some(&c.body)
                            } else {
                                None
                            }
                        });
                        let body = closure.map(|e| match unwrap(e) {
                            Expr::Block(b) => b.block.clone(),
                            Expr::Async(a) => a.block.clone(),
                            other => syn::parse_quote!({#other}),
                        });
                        let flow_steps = body.as_ref().map(flow).unwrap_or_default();
                        let id = format!(
                            "schedule::{}",
                            crate::digest(&format!(
                                "{}:{}:{}:{}:{}",
                                self.function.file,
                                root.method,
                                target,
                                text(expr),
                                closure.is_some()
                            ))
                        );
                        self.graph.node(&id,"schedule",&target,json!({"file":self.function.file,"line":expr.span().start().line,"flowSteps":flow_steps,"schedule":{"type":root.method.to_string(),"target":target,"frequency":frequency_name,"frequencyArguments":arguments,"cadence":cadence,"timezone":timezone,"modifiers":modifiers}}));
                        if closure.is_some() {
                            let loc = location(&self.function.file, root.span());
                            let symbol = format!(
                                "crate::{{{{scheduled}}}}:{}:{}:{}",
                                self.function.file, loc.line, loc.column
                            );
                            if self.functions.contains_key(&symbol) {
                                self.graph.edge(
                                    &id,
                                    &fn_id(&symbol),
                                    "runs",
                                    "schedule-to-closure",
                                );
                            }
                        }
                        for (symbol, c) in self.functions {
                            if root.method == "command"
                                && attr_arg(&c.function.item.attrs, "command").is_some_and(|s| {
                                    s.split_whitespace().next() == target.split_whitespace().next()
                                })
                            {
                                self.graph
                                    .edge(&id, &fn_id(symbol), "runs", "schedule-to-command");
                            }
                            if root.method == "job"
                                && c.owner == target
                                && c.function.item.sig.ident == "handle"
                            {
                                self.graph.edge(
                                    &id,
                                    &fn_id(symbol),
                                    "dispatches",
                                    "schedule-to-job",
                                );
                            }
                        }
                    }
                }
                syn::visit::visit_stmt(self, stmt);
            }
        }
        for f in functions.values() {
            let receivers = f
                .function
                .item
                .sig
                .inputs
                .iter()
                .filter_map(|arg| {
                    if let FnArg::Typed(t) = arg {
                        type_path(return_inner(&t.ty))
                            .and_then(|p| self.resolve(&f.function.module, &p))
                            .filter(|p| p == "laravel::schedule::Schedule")
                            .and_then(|_| bound_identifier(&t.pat))
                    } else {
                        None
                    }
                })
                .collect();
            Schedules {
                source: self,
                function: &f.function,
                graph,
                functions,
                receivers,
            }
            .visit_block(&f.function.item.block);
        }
    }
}
fn broadcast_pattern(expr: &Expr) -> (String, bool) {
    if let Some(lit) = literal(unwrap(expr)) {
        return (lit, false);
    }
    if let Expr::Macro(m) = unwrap(expr)
        && m.mac.path.is_ident("format")
        && let Ok(args) = m
            .mac
            .parse_body_with(syn::punctuated::Punctuated::<Expr, Token![,]>::parse_terminated)
        && let Some(mut format) = args.first().and_then(literal)
    {
        for arg in args.iter().skip(1) {
            let label = match unwrap(arg) {
                Expr::Field(f) => text(&f.member),
                Expr::Path(p) => path_string(&p.path),
                _ => return (format, true),
            };
            if let Some(at) = format.find("{}") {
                format.replace_range(at..at + 2, &format!("{{{label}}}"));
            }
        }
        return (format, false);
    }
    (text(expr), true)
}
fn camel_relation(kind: &str) -> &str {
    match kind {
        "has_many" => "hasMany",
        "has_one" => "hasOne",
        "belongs_to" => "belongsTo",
        "belongs_to_many" => "belongsToMany",
        "has_many_through" => "hasManyThrough",
        "has_one_through" => "hasOneThrough",
        "morph_many" => "morphMany",
        "morph_one" => "morphOne",
        "morph_to" => "morphTo",
        "morph_to_many" => "morphToMany",
        "morphed_by_many" => "morphedByMany",
        _ => kind,
    }
}

type HttpChain = Vec<(String, Vec<Expr>, Span)>;
type HttpBindings = BTreeMap<String, HttpChain>;

#[derive(Clone)]
struct TraceBindings {
    locals: Vec<BTreeMap<String, String>>,
    strings: Vec<BTreeMap<String, BTreeSet<String>>>,
    http: Vec<HttpBindings>,
}
struct Trace<'a> {
    source: &'a Source,
    functions: &'a BTreeMap<String, Callable>,
    types: &'a BTreeMap<String, (&'a Item, &'a str, &'a str, String)>,
    callable: &'a Callable,
    symbol: &'a str,
    graph: &'a BrainGraph,
    output: &'a mut BrainGraph,
    diagnostics: &'a mut Vec<Value>,
    locals: Vec<BTreeMap<String, String>>,
    imports: Vec<Scope>,
    strings: Vec<BTreeMap<String, BTreeSet<String>>>,
    queries: Vec<Value>,
    cache: Vec<Value>,
    flow_effects: Vec<crate::incremental::FlowEffect>,
    http: Vec<Value>,
    http_seen: BTreeSet<(usize, usize)>,
    http_bindings: Vec<HttpBindings>,
    loop_depth: usize,
    macro_depth: usize,
    n1: bool,
    regions: Vec<(String, String)>,
    region_members: BTreeMap<String, (String, Vec<String>)>,
}
impl Trace<'_> {
    fn bindings(&self) -> TraceBindings {
        TraceBindings {
            locals: self.locals.clone(),
            strings: self.strings.clone(),
            http: self.http_bindings.clone(),
        }
    }
    fn restore_bindings(&mut self, bindings: TraceBindings) {
        self.locals = bindings.locals;
        self.strings = bindings.strings;
        self.http_bindings = bindings.http;
    }
    // Keep only settings established on every possible control-flow path.
    fn merge_bindings(&mut self, other: TraceBindings) {
        for (right, left) in self.http_bindings.iter_mut().zip(other.http) {
            for (key, chain) in right.iter_mut() {
                let Some(other) = left.get(key) else {
                    chain.clear();
                    continue;
                };
                let right_last: BTreeMap<_, _> = chain
                    .iter()
                    .map(|(method, args, span)| (method.clone(), (args.clone(), *span)))
                    .collect();
                let left_last: BTreeMap<_, _> = other
                    .iter()
                    .map(|(method, args, _)| (method, args))
                    .collect();
                *chain = right_last
                    .into_iter()
                    .filter_map(|(method, (args, span))| {
                        left_last
                            .get(&method)
                            .is_some_and(|other| *other == &args)
                            .then_some((method, args, span))
                    })
                    .collect();
            }
        }
        for (right, left) in self.strings.iter_mut().zip(other.strings) {
            for (key, value) in right.iter_mut() {
                match left.get(key) {
                    Some(other) if !value.is_empty() && !other.is_empty() => {
                        value.extend(other.iter().cloned());
                        if value.len() > 16 {
                            value.clear();
                        }
                    }
                    _ => value.clear(),
                }
            }
        }
        for (right, left) in self.locals.iter_mut().zip(other.locals) {
            for (key, value) in right.iter_mut() {
                if left.get(key) != Some(value) {
                    *value = "<unknown>".into();
                }
            }
        }
    }

    fn resolve(&self, path: &str) -> Option<String> {
        let (head, tail) = path.split_once("::").unwrap_or((path, ""));
        for scope in self.imports.iter().rev() {
            if let Some(targets) = scope.imports.get(head) {
                if targets.len() != 1 {
                    return None;
                }
                let path = if tail.is_empty() {
                    targets[0].clone()
                } else {
                    format!("{}::{tail}", targets[0])
                };
                return self.source.resolve(&self.callable.function.module, &path);
            }
        }
        resolved(
            self.source,
            &self.callable.function.module,
            path,
            &self.callable.owner,
        )
    }
    fn local(&self, p: &str) -> Option<String> {
        self.locals
            .iter()
            .rev()
            .find_map(|scope| scope.get(p).cloned())
    }
    fn string_values(&self, expr: &Expr) -> Option<BTreeSet<String>> {
        match unwrap(expr) {
            Expr::Lit(ExprLit {
                lit: Lit::Str(s), ..
            }) => Some(BTreeSet::from([s.value()])),
            Expr::Path(p) => self
                .strings
                .iter()
                .rev()
                .find_map(|s| s.get(&path_string(&p.path)).cloned())
                .filter(|v| !v.is_empty()),
            Expr::Block(b) => b.block.stmts.last().and_then(|s| {
                if let Stmt::Expr(e, None) = s {
                    self.string_values(e)
                } else {
                    None
                }
            }),
            Expr::If(i) => {
                let mut values = self.string_values(&Expr::Block(ExprBlock {
                    attrs: vec![],
                    label: None,
                    block: i.then_branch.clone(),
                }))?;
                values.extend(self.string_values(&i.else_branch.as_ref()?.1)?);
                (values.len() <= 16).then_some(values)
            }
            Expr::Match(m) => {
                let mut values = BTreeSet::new();
                for arm in &m.arms {
                    values.extend(self.string_values(&arm.body)?);
                }
                (!values.is_empty() && values.len() <= 16).then_some(values)
            }
            _ => None,
        }
    }
    fn infer(&self, expr: &Expr) -> Option<String> {
        match unwrap(expr) {
            Expr::Path(p) => {
                let p = path_string(&p.path);
                self.local(&p).or_else(|| self.resolve(&p))
            }
            Expr::Struct(s) => self.resolve(&path_string(&s.path)),
            Expr::Closure(_) => Some("<closure>".into()),
            Expr::Field(field) => {
                let owner = self.infer(&field.base)?;
                let (item, module, _, _) = self.types.get(&owner)?;
                let Item::Struct(s) = item else {
                    return None;
                };
                let Member::Named(member) = &field.member else {
                    return None;
                };
                let f = s.fields.iter().find(|f| f.ident.as_ref() == Some(member))?;
                type_path(return_inner(&f.ty)).and_then(|p| self.source.resolve(module, &p))
            }
            Expr::Call(c) => {
                let symbol = base_path(&c.func).and_then(|p| self.resolve(&p))?;
                if self.types.contains_key(&symbol) {
                    return Some(symbol);
                }
                if let Some(f) = self.functions.get(&symbol)
                    && let ReturnType::Type(_, t) = &f.function.item.sig.output
                {
                    let inner = return_inner(t);
                    return type_path(inner)
                        .and_then(|p| resolved(self.source, &f.function.module, &p, &f.owner));
                }
                let owner = symbol.rsplit_once("::")?.0;
                (self.types.contains_key(owner)
                    || owner.starts_with("laravel::")
                    || owner.starts_with("reqwest::")
                    || owner.starts_with("curl::easy::"))
                .then(|| owner.into())
            }
            Expr::MethodCall(c) => {
                let owner = self.infer(&c.receiver)?;
                let symbol = format!("{owner}::{}", c.method);
                if let Some(model) = self.source.models.get(&owner)
                    && let Some(field) = model
                        .item
                        .fields
                        .iter()
                        .find(|f| f.ident.as_ref().is_some_and(|i| i == &c.method))
                    && field.attrs.iter().any(|a| {
                        ["has_many", "has_one", "belongs_to", "belongs_to_many"]
                            .contains(&attr_name(a).as_str())
                    })
                {
                    return type_path(return_inner(&field.ty))
                        .and_then(|p| self.source.resolve(&model.module, &p));
                }
                if let Some(f) = self.functions.get(&symbol)
                    && let ReturnType::Type(_, t) = &f.function.item.sig.output
                {
                    return type_path(return_inner(t))
                        .and_then(|p| resolved(self.source, &f.function.module, &p, &f.owner));
                }
                if let Some((Item::Trait(t), module, _, _)) = self.types.get(&owner)
                    && !has_cfg(&t.attrs)
                    && let Some(method) = t.items.iter().find_map(|item| {
                        if let TraitItem::Fn(f) = item
                            && f.sig.ident == c.method
                            && !has_cfg(&f.attrs)
                        {
                            Some(f)
                        } else {
                            None
                        }
                    })
                    && let ReturnType::Type(_, ty) = &method.sig.output
                {
                    return type_path(return_inner(ty))
                        .and_then(|p| resolved(self.source, module, &p, &owner));
                }
                Some(owner)
            }
            _ => None,
        }
    }
    fn job_members(&self, expression: &Expr, remaining: &mut usize) -> Vec<String> {
        if *remaining == 0 {
            return vec![String::new()];
        }
        *remaining -= 1;
        match unwrap(expression) {
            Expr::Array(a) => a
                .elems
                .iter()
                .flat_map(|e| self.job_members(e, remaining))
                .collect(),
            Expr::Tuple(a) => a
                .elems
                .iter()
                .flat_map(|e| self.job_members(e, remaining))
                .collect(),
            Expr::Macro(m) => self
                .source
                .macro_expressions(&self.callable.function.module, &m.mac)
                .ok()
                .flatten()
                .map(|items| {
                    items
                        .iter()
                        .flat_map(|e| self.job_members(e, remaining))
                        .collect()
                })
                .unwrap_or_else(|| vec![String::new()]),
            e => vec![
                self.infer(e)
                    .filter(|target| self.types.get(target).is_some_and(|t| t.3 == "job"))
                    .map(|s| type_id(&s, &self.source.models))
                    .unwrap_or_default(),
            ],
        }
    }
    fn group_members(&self, expression: &Expr) -> Vec<String> {
        match unwrap(expression) {
            Expr::Call(c) => c
                .args
                .iter()
                .flat_map(|e| self.job_members(e, &mut 256))
                .collect(),
            Expr::MethodCall(c) => {
                let mut jobs = self.group_members(&c.receiver);
                if c.method == "then" {
                    jobs.extend(c.args.iter().flat_map(|e| self.job_members(e, &mut 256)));
                }
                jobs
            }
            _ => vec![],
        }
    }
    fn record_job_group(&mut self, expression: &Expr, kind: &str, id: &str) {
        // The enclosing pending chain and its root share a source start; collect once in source order.
        let marker = format!("{id}::job-group");
        if self.region_members.contains_key(&marker) {
            return;
        }
        let jobs = self.group_members(expression);
        self.region_members
            .insert(marker, ("internal-job-group".into(), vec![]));
        if jobs.iter().any(String::is_empty) {
            self.diagnostics.push(json!({"code":"unresolved_dispatch","subject":self.symbol,"message":"A job chain or batch contains members that cannot be resolved statically; known members are still shown.","line":expression.span().start().line}));
        }
        for job in jobs.iter().filter(|j| !j.is_empty()) {
            self.connect(job, "queues", "dispatches");
        }
        if self.source.job_groups {
            self.region_members.insert(id.into(), (kind.into(), jobs));
        }
    }
    fn connect(&mut self, target: &str, label: &str, kind: &str) {
        self.output
            .edge_occurrence(&fn_id(self.symbol), target, label, kind);
        for (id, kind) in &self.regions {
            if kind == "chain" || kind == "batch" {
                continue;
            }
            let entry = self
                .region_members
                .entry(if kind == "rollback" {
                    format!("{id}::rollback")
                } else {
                    id.clone()
                })
                .or_insert_with(|| (kind.clone(), vec![]));
            if !entry.1.iter().any(|t| t == target) {
                entry.1.push(target.into());
            }
        }
    }
    fn query(&mut self, owner: &str, method: &str, span: Span) {
        if !self.source.models.contains_key(owner)
            || ![
                "find",
                "find_or_fail",
                "first",
                "first_or_fail",
                "get",
                "all",
                "count",
                "exists",
                "create",
                "insert",
                "update",
                "delete",
                "save",
                "load",
                "load_where",
                "load_missing",
                "attach_missing",
                "pluck",
                "paginate",
            ]
            .contains(&method)
        {
            return;
        }
        let table = self
            .graph
            .nodes
            .iter()
            .find(|n| n.id == type_id(owner, &self.source.models))
            .and_then(|n| n.data["table"].as_str())
            .unwrap_or("")
            .to_owned();
        self.queries
            .push(json!({"type":"eloquent","model":owner,"table":table,"operation":method}));
        self.mark_query(span);
        self.connect(&type_id(owner, &self.source.models), method, "queries");
    }
    fn mark_query(&mut self, span: Span) {
        let n1 = self.loop_depth > 0;
        self.n1 |= n1;
        self.flow_effects.push(crate::incremental::FlowEffect {
            start: (span.start().line, span.start().column),
            end: (span.end().line, span.end().column),
            kind: "query".into(),
            data: json!({"n1":n1}),
        });
    }
    fn http_chain(&self, expr: &Expr) -> Vec<(String, Vec<Expr>, Span)> {
        let bindings = self
            .http_bindings
            .iter()
            .flat_map(|scope| scope.iter().map(|(k, v)| (k.clone(), v.clone())))
            .collect();
        self.http_chain_in(
            expr,
            &self.callable.function.module,
            &self.callable.owner,
            &bindings,
            0,
        )
    }
    fn http_chain_in(
        &self,
        expr: &Expr,
        module: &str,
        owner: &str,
        bindings: &HttpBindings,
        depth: usize,
    ) -> Vec<(String, Vec<Expr>, Span)> {
        if depth >= 32 {
            return vec![];
        }
        let target = match unwrap(expr) {
            Expr::Call(c) => {
                base_path(&c.func).and_then(|p| resolved(self.source, module, &p, owner))
            }
            Expr::MethodCall(c) => {
                let receiver = if matches!(unwrap(&c.receiver),Expr::Path(p) if p.path.is_ident("self"))
                {
                    Some(owner.to_owned())
                } else {
                    self.infer(&c.receiver)
                };
                receiver.map(|r| format!("{r}::{}", c.method))
            }
            _ => None,
        };
        if let Some(function) = target.as_ref().and_then(|t| self.functions.get(t)) {
            let return_type = match &function.function.item.sig.output {
                ReturnType::Type(_, t) => type_path(return_inner(t)).and_then(|p| {
                    resolved(self.source, &function.function.module, &p, &function.owner)
                }),
                _ => None,
            };
            if return_type.as_ref().is_some_and(|t| {
                t.starts_with("laravel::http::client::") || t.starts_with("reqwest::")
            }) {
                let args: Vec<&Expr> = match unwrap(expr) {
                    Expr::Call(c) => c.args.iter().collect(),
                    Expr::MethodCall(c) => c.args.iter().collect(),
                    _ => vec![],
                };
                let mut local = BTreeMap::new();
                for (parameter, arg) in function
                    .function
                    .item
                    .sig
                    .inputs
                    .iter()
                    .filter_map(|p| {
                        if let FnArg::Typed(p) = p {
                            bound_identifier(&p.pat)
                        } else {
                            None
                        }
                    })
                    .zip(args)
                {
                    local.insert(
                        parameter,
                        self.http_chain_in(arg, module, owner, bindings, depth + 1),
                    );
                }
                for statement in &function.function.item.block.stmts {
                    match statement {
                        Stmt::Local(l) => {
                            if let Some(id) = bound_identifier(&l.pat) {
                                let chain = l
                                    .init
                                    .as_ref()
                                    .map(|i| {
                                        self.http_chain_in(
                                            &i.expr,
                                            &function.function.module,
                                            &function.owner,
                                            &local,
                                            depth + 1,
                                        )
                                    })
                                    .unwrap_or_default();
                                local.insert(id, chain);
                            }
                        }
                        Stmt::Expr(e, semi) => {
                            if let Expr::Return(r) = e {
                                return r
                                    .expr
                                    .as_ref()
                                    .map(|e| {
                                        self.http_chain_in(
                                            e,
                                            &function.function.module,
                                            &function.owner,
                                            &local,
                                            depth + 1,
                                        )
                                    })
                                    .unwrap_or_default();
                            }
                            if semi.is_none() {
                                return self.http_chain_in(
                                    e,
                                    &function.function.module,
                                    &function.owner,
                                    &local,
                                    depth + 1,
                                );
                            }
                        }
                        _ => {}
                    }
                }
                return vec![];
            }
        }
        match unwrap(expr) {
            Expr::Path(p) => bindings
                .get(&path_string(&p.path))
                .cloned()
                .unwrap_or_default(),
            Expr::Field(_) => bindings
                .get(&effects::text(unwrap(expr)))
                .cloned()
                .unwrap_or_default(),
            Expr::MethodCall(c) => {
                let mut chain = self.http_chain_in(&c.receiver, module, owner, bindings, depth + 1);
                chain.push((
                    c.method.to_string(),
                    c.args.iter().cloned().collect(),
                    c.span(),
                ));
                chain
            }
            Expr::Call(c) => {
                let raw = base_path(&c.func).unwrap_or_default();
                if ["Some", "Ok", "Box::new", "Arc::new"].contains(&raw.as_str())
                    && c.args.len() == 1
                {
                    return self.http_chain_in(&c.args[0], module, owner, bindings, depth + 1);
                }
                vec![(
                    name(&raw).into(),
                    c.args.iter().cloned().collect(),
                    c.span(),
                )]
            }
            _ => vec![],
        }
    }
    fn http_url(&self, expr: &Expr) -> (Option<String>, &'static str, String) {
        let dynamic = || (None, "dynamic", String::new());
        match unwrap(expr) {
            Expr::Lit(ExprLit {
                lit: Lit::Str(s), ..
            }) => (Some(s.value()), "literal", String::new()),
            Expr::Binary(b) if matches!(b.op, BinOp::Add(_)) => {
                let left = self.http_url(&b.left);
                let right = self.http_url(&b.right);
                (
                    Some(format!(
                        "{}{}",
                        left.0.unwrap_or_else(|| "…".into()),
                        right.0.unwrap_or_else(|| "…".into())
                    )),
                    "constructed",
                    String::new(),
                )
            }
            Expr::Call(c) => {
                let raw = base_path(&c.func).unwrap_or_default();
                let path = self.resolve(&raw).unwrap_or(raw.clone());
                if ["laravel::config", "laravel::config::config"].contains(&path.as_str()) {
                    return (None, "config", String::new());
                }
                if [
                    "String::from",
                    "std::string::String::from",
                    "alloc::string::String::from",
                ]
                .contains(&raw.as_str())
                    && c.args.len() == 1
                {
                    return self.http_url(&c.args[0]);
                }
                dynamic()
            }
            Expr::Field(f) => {
                let base = self.http_url(&f.base);
                if base.1 == "config" {
                    let field = effects::text(&f.member);
                    return (
                        None,
                        "config",
                        if base.2.is_empty() {
                            field
                        } else {
                            format!("{}.{}", base.2, field)
                        },
                    );
                }
                dynamic()
            }
            Expr::MethodCall(c) => {
                let base = self.http_url(&c.receiver);
                if ["clone", "to_owned", "to_string"].contains(&c.method.to_string().as_str())
                    && c.args.is_empty()
                {
                    return base;
                }
                if base.1 == "config"
                    && c.method == "section"
                    && let Some(types) = &c.turbofish
                    && let Some(GenericArgument::Type(ty)) = types.args.first()
                {
                    return (None, "config", effects::text(ty).replace(' ', ""));
                }
                dynamic()
            }
            Expr::Macro(m) => {
                let raw = path_string(&m.mac.path);
                let resolved = self.resolve(&raw).unwrap_or_default();
                let local=self.source.items.iter().any(|(item,module,_)|matches!(item,Item::Macro(def) if def.ident.as_ref().is_some_and(|id|format!("{module}::{id}")==resolved)));
                if local
                    || !(raw == "format"
                        || ["std::format", "alloc::format"].contains(&resolved.as_str()))
                {
                    return dynamic();
                }
                use syn::parse::Parser;
                let Ok(args) = syn::punctuated::Punctuated::<Expr, Token![,]>::parse_terminated
                    .parse2(m.mac.tokens.clone())
                else {
                    return dynamic();
                };
                let Some(template) = args.first().and_then(literal) else {
                    return dynamic();
                };
                let mut chars = template.chars().peekable();
                let mut out = String::new();
                let mut computed = false;
                while let Some(ch) = chars.next() {
                    if ch == '{' {
                        if chars.peek() == Some(&'{') {
                            chars.next();
                            out.push('{');
                        } else {
                            computed = true;
                            out.push('…');
                            for c in chars.by_ref() {
                                if c == '}' {
                                    break;
                                }
                            }
                        }
                    } else if ch == '}' && chars.peek() == Some(&'}') {
                        chars.next();
                        out.push('}');
                    } else {
                        out.push(ch);
                    }
                }
                (
                    Some(out),
                    if computed { "constructed" } else { "literal" },
                    String::new(),
                )
            }
            _ => dynamic(),
        }
    }
    fn effect(&mut self, path: &str, method: &str, args: Vec<&Expr>, whole: &Expr) {
        if ["authorize", "can", "cannot"].contains(&method)
            && let Some(Expr::Path(p)) = args.first().copied()
            && let Some(symbol) = self.resolve(&path_string(&p.path))
            && self.functions.contains_key(&symbol)
        {
            self.connect(&fn_id(&symbol), "authorizes", "calls");
        }
        let engine = if path == "laravel::inertia::render" {
            Some("inertia")
        } else if path == "laravel::view::view"
            || path == "laravel::view::make"
            || path == "laravel::view::render"
        {
            Some("template")
        } else {
            None
        };
        if let Some(engine) = engine {
            if let Some(views) = args.first().and_then(|e| self.string_values(e)) {
                let multiple = views.len() > 1;
                for view in views {
                    let mut candidates = vec![];
                    if engine == "inertia" {
                        for root in [
                            "resources/js/pages",
                            "resources/js/Pages",
                            "resources/frontend/pages",
                        ] {
                            for extension in ["tsx", "jsx", "vue", "svelte", "ts", "js"] {
                                candidates.push(format!("{root}/{view}.{extension}"));
                                candidates.push(format!("{root}/{view}/index.{extension}"));
                            }
                        }
                    } else {
                        candidates.push(super::views::file_for(&view));
                    }
                    let mut files = BTreeMap::new();
                    for file in candidates {
                        if let Ok(real) = crate::intelligence::source_path(&self.source.root, &file)
                        {
                            files.entry(real).or_insert(file);
                        }
                    }
                    let file = if files.len() == 1 {
                        files.values().next().unwrap().as_str()
                    } else {
                        ""
                    };
                    let id = format!("view::{engine}::{view}");
                    self.output.node(&id, "view", &view, json!({"view":view,"engine":engine,"file":file,"members":[],"sourceLanguage":if engine=="inertia"{"typescript"}else{"html"}}));
                    self.connect(
                        &id,
                        if multiple { "may render" } else { "renders" },
                        "renders",
                    );
                }
            } else {
                self.diagnostics.push(json!({"code":"dynamic_view","subject":self.symbol,"message":"Rendered view name is computed; target unresolved.","line":whole.span().start().line}));
            }
        }
        if self.source.cache_operations && path.starts_with("laravel::cache") {
            let mut chain = vec![];
            super::effects::call_chain(whole, &mut chain);
            // get()/block() on an atomic lock do not read a cache key. Keep the
            // operation and arguments of the constructor, including its lease TTL.
            let lock = chain
                .iter()
                .find(|(name, _, _)| ["lock", "restore_lock"].contains(&name.as_str()));
            let method = lock.map_or(method, |(name, _, _)| name.as_str());
            let args = lock.map_or(args.as_slice(), |(_, args, _)| args.as_slice());
            let kind = match method {
                "get" | "many" | "has" | "remember" | "remember_forever" | "flexible" => "read",
                "put" | "put_many" | "forever" | "add" | "increment" | "decrement" => "write",
                "forget" | "flush" | "pull" => "invalidate",
                "lock" | "restore_lock" => "lock",
                _ => "",
            };
            if !kind.is_empty() {
                let key = args.first().and_then(|e| {
                    if method == "put_many" {
                        let Expr::Array(array) = unwrap(e) else {
                            return None;
                        };
                        array
                            .elems
                            .iter()
                            .map(|e| match unwrap(e) {
                                Expr::Tuple(t) => t.elems.first().and_then(|e| literal(unwrap(e))),
                                _ => None,
                            })
                            .collect::<Option<Vec<_>>>()
                            .map(|keys| keys.join(", "))
                    } else {
                        literal(unwrap(e))
                    }
                });
                let pattern=args.first().and_then(|expr| {
                    if let Some(pattern)=super::effects::concatenated_key(expr){return Some(pattern);}
                    if let Expr::Path(p)=unwrap(expr) && p.path.segments.len()>1 {return Some(path_string(&p.path));}
                    let Expr::Macro(m)=unwrap(expr) else{return None;};
                    let raw=path_string(&m.mac.path);let resolved=self.resolve(&raw)?;
                    let local=self.source.items.iter().any(|(item,module,_)|matches!(item,Item::Macro(def) if def.ident.as_ref().is_some_and(|id|format!("{module}::{id}")==resolved)));
                    if local || !(raw=="format" || ["std::format","alloc::format"].contains(&resolved.as_str())) {return None;}
                    use syn::parse::Parser;
                    let args=syn::punctuated::Punctuated::<Expr,Token![,]>::parse_terminated.parse2(m.mac.tokens.clone()).ok()?;
                    literal(args.first()?)
                });
                let store = chain
                    .iter()
                    .rev()
                    .find(|(name, _, _)| name == "store")
                    .and_then(|(_, args, _)| args.first().and_then(|e| literal(e)))
                    .unwrap_or_default();
                let ttl_index = match method {
                    "put" | "add" => Some(2),
                    "remember" | "lock" | "put_many" => Some(1),
                    _ => None,
                };
                let ttl = ttl_index
                    .and_then(|index| args.get(index))
                    .map(|e| super::metadata::constant(e))
                    .filter(Value::is_number)
                    .unwrap_or(Value::Null);
                let operation = json!({"kind":kind,"method":method,"key":key.clone().or(pattern.clone()).unwrap_or_default(),"keyKind":if key.is_some(){"literal"}else if pattern.is_some(){"constructed"}else if args.is_empty(){"none"}else{"computed"},"store":store,"tags":[],"ttl":ttl});
                let span = whole.span();
                self.flow_effects.push(crate::incremental::FlowEffect {
                    start: (span.start().line, span.start().column),
                    end: (span.end().line, span.end().column),
                    kind: "cache".into(),
                    data: operation.clone(),
                });
                self.cache.push(operation);
            }
        }
        if self.source.outgoing_http
            && ["curl::easy::Easy", "curl::easy::Easy2"].contains(&path)
            && method == "perform"
        {
            let chain = self.http_chain(whole);
            let arg = |name: &str| {
                chain
                    .iter()
                    .rev()
                    .find(|(m, _, _)| m == name)
                    .and_then(|(_, args, _)| args.first())
            };
            let (url, source, key) =
                arg("url")
                    .map(|e| self.http_url(e))
                    .unwrap_or((None, "dynamic", String::new()));
            let mut verb = "GET".to_string();
            for (method, args, _) in &chain {
                if ["post", "get", "upload", "nobody"].contains(&method.as_str()) {
                    match args
                        .first()
                        .map(super::metadata::constant)
                        .and_then(|v| v.as_bool())
                    {
                        Some(true) => {
                            verb = match method.as_str() {
                                "post" => "POST",
                                "upload" => "PUT",
                                "nobody" => "HEAD",
                                _ => "GET",
                            }
                            .into()
                        }
                        Some(false) if method != "get" => verb = "GET".into(),
                        None => verb.clear(),
                        _ => {}
                    }
                }
            }
            if let Some(custom) = arg("custom_request") {
                verb = literal(custom).unwrap_or_default();
            }
            let host = url
                .as_ref()
                .and_then(|u| reqwest::Url::parse(u).ok())
                .and_then(|u| u.host_str().map(str::to_owned))
                .unwrap_or_default();
            let call = json!({"client":"curl","method":verb,"url":url.unwrap_or_default(),"host":host,"urlSource":source,"configKey":key,"timeout":arg("timeout").map(super::metadata::constant).filter(Value::is_number).unwrap_or(Value::Null),"retryTimes":null,"retrySleep":null,"async":false});
            let span = whole.span();
            self.flow_effects.push(crate::incremental::FlowEffect {
                start: (span.start().line, span.start().column),
                end: (span.end().line, span.end().column),
                kind: "http".into(),
                data: call.clone(),
            });
            self.http.push(call);
        }
        if self.source.outgoing_http
            && (path.starts_with("laravel::http::client") || path.starts_with("reqwest::"))
        {
            let chain = self.http_chain(whole);
            if let Some((verb, values, span)) = chain.iter().rev().find(|(method, _, _)| {
                ["get", "post", "put", "patch", "delete", "head", "request"]
                    .contains(&method.as_str())
            }) && self
                .http_seen
                .insert((span.start().line, span.start().column))
            {
                let (mut url, mut url_source, mut config_key) = values
                    .get(if verb == "request" { 1 } else { 0 })
                    .map(|e| self.http_url(e))
                    .unwrap_or((None, "dynamic", String::new()));
                let base = chain
                    .iter()
                    .rev()
                    .find(|(method, _, _)| method == "base_url")
                    .and_then(|(_, values, _)| values.first())
                    .map(|e| self.http_url(e));
                if let Some((base, source, key)) = base
                    && url
                        .as_ref()
                        .is_some_and(|v| !v.starts_with("http://") && !v.starts_with("https://"))
                {
                    if let Some(base) = base {
                        url = Some(format!(
                            "{}/{}",
                            base.trim_end_matches('/'),
                            url.unwrap().trim_start_matches('/')
                        ));
                    }
                    if source != "literal" {
                        url_source = source;
                        config_key = key;
                    }
                }
                let option = |method: &str, index: usize| {
                    chain
                        .iter()
                        .rev()
                        .find(|(m, _, _)| m == method)
                        .and_then(|(_, v, _)| v.get(index))
                        .map(|e| {
                            let value = super::metadata::constant(e);
                            if method == "retry" && index == 1 && !matches!(unwrap(e), Expr::Lit(_))
                            {
                                value
                                    .as_f64()
                                    .map(|seconds| json!(seconds * 1000.0))
                                    .unwrap_or(Value::Null)
                            } else {
                                value
                            }
                        })
                        .filter(Value::is_number)
                        .unwrap_or(Value::Null)
                };
                let host = url
                    .as_ref()
                    .and_then(|u| reqwest::Url::parse(u).ok())
                    .and_then(|u| u.host_str().map(str::to_owned))
                    .unwrap_or_default();
                let verb = if verb == "request" {
                    values
                        .first()
                        .and_then(base_path)
                        .map(|p| name(&p).to_owned())
                        .unwrap_or_default()
                } else {
                    verb.to_uppercase()
                };
                let call = json!({"client":if path.starts_with("reqwest"){"reqwest"}else{"laravel"},"method":verb,"url":url.clone().unwrap_or_default(),"host":host,"urlSource":url_source,"configKey":config_key,"timeout":option("timeout",0),"retryTimes":option("retry",0),"retrySleep":option("retry",1),"async":!path.contains("::blocking::")});
                let span = whole.span();
                self.flow_effects.push(crate::incremental::FlowEffect {
                    start: (span.start().line, span.start().column),
                    end: (span.end().line, span.end().column),
                    kind: "http".into(),
                    data: call.clone(),
                });
                self.http.push(call);
            }
        }
        if (path.starts_with("laravel::mail::") || path.starts_with("laravel::notification::"))
            && ["send", "queue", "send_background"].contains(&method)
            && let Some(target) = args
                .first()
                .and_then(|e| self.infer(e))
                .filter(|t| self.types.contains_key(t))
        {
            self.connect(&type_id(&target, &self.source.models), method, "delivers");
        }
        let configured = self.source.dispatch_helpers.contains(path)
            || self.source.dispatch_helpers.contains(method);
        let native = [
            "dispatch",
            "dispatch_sync",
            "dispatch_after_response",
            "event",
        ]
        .contains(&method)
            && (path.starts_with("laravel::queue::")
                || path.starts_with("laravel::event::")
                || path.starts_with("laravel::broadcast::")
                || self
                    .types
                    .get(path)
                    .is_some_and(|t| ["job", "event"].contains(&t.3.as_str())));
        if native || configured {
            let target = self
                .infer(whole)
                .filter(|t| self.types.contains_key(t))
                .or_else(|| {
                    args.first()
                        .and_then(|e| self.infer(e))
                        .filter(|t| self.types.contains_key(t))
                });
            if let Some(target) = target {
                self.connect(
                    &type_id(&target, &self.source.models),
                    "dispatch",
                    "dispatches",
                );
            } else {
                self.diagnostics.push(json!({"code":"unresolved_dispatch","subject":self.symbol,"message":"Dispatch target cannot be resolved statically.","line":whole.span().start().line}));
            }
        }
    }
    fn finish(mut self) -> TraceFacts {
        self.region_members
            .retain(|_, (kind, _)| kind != "internal-job-group");
        let mut seen_http = BTreeSet::new();
        self.http.retain(|call| seen_http.insert(call.to_string()));
        let mut seen_cache = BTreeSet::new();
        self.cache
            .retain(|operation| seen_cache.insert(operation.to_string()));
        self.queries.sort_by_key(Value::to_string);
        self.queries.dedup();
        TraceFacts {
            flow_effects: self.flow_effects,
            queries: self.queries,
            cache: self.cache,
            http: self.http,
            n1: self.n1,
            regions: self.region_members,
            ..Default::default()
        }
    }
}

pub(super) fn return_inner(ty: &Type) -> &Type {
    if let Type::Reference(r) = ty {
        return return_inner(&r.elem);
    }
    if let Type::Path(p) = ty
        && p.path.segments.last().is_some_and(|s| {
            [
                "Builder",
                "HasMany",
                "HasOne",
                "BelongsTo",
                "BelongsToMany",
                "Result",
                "Option",
                "Arc",
                "Box",
                "Event",
                "Inject",
                "Authenticated",
                "Valid",
                "Query",
            ]
            .contains(&s.ident.to_string().as_str())
        })
        && let Some(t) = first_type(&p.path)
    {
        return return_inner(t);
    }
    ty
}
impl<'ast> Visit<'ast> for Trace<'_> {
    fn visit_block(&mut self, b: &'ast Block) {
        let inherited_regions = self.regions.clone();
        self.http_bindings.push(BTreeMap::new());
        self.locals.push(BTreeMap::new());
        self.strings.push(BTreeMap::new());
        let mut scope = Scope::default();
        for statement in &b.stmts {
            if let Stmt::Item(Item::Use(import)) = statement {
                import_tree(&import.tree, "", &mut scope);
            }
        }
        self.imports.push(scope);
        let mut manual = BTreeMap::<String, String>::new();
        for statement in &b.stmts {
            self.visit_stmt(statement);
            if let Stmt::Local(local) = statement
                && let Some(init) = &local.init
                && let Some(variable) = bound_identifier(&local.pat)
            {
                let begins = match unwrap(&init.expr) {
                    Expr::Call(c) => {
                        base_path(&c.func).and_then(|p| self.resolve(&p)).as_deref()
                            == Some("laravel::db::begin")
                    }
                    Expr::MethodCall(c) => {
                        c.method == "begin"
                            && self.infer(&c.receiver).is_some_and(|p| {
                                p == "laravel::db" || p.starts_with("laravel::db::")
                            })
                    }
                    _ => false,
                };
                if begins && self.source.transactions {
                    let id = format!(
                        "{}:{}:{}:manual:{variable}",
                        self.symbol,
                        local.span().start().line,
                        local.span().start().column
                    );
                    self.regions.push((id.clone(), "transaction".into()));
                    manual.insert(variable, id);
                }
            }
            if let Stmt::Expr(expr, _) = statement {
                let end = match unwrap(expr) {
                    Expr::MethodCall(c) if c.method == "commit" || c.method == "rollback" => {
                        base_path(&c.receiver)
                    }
                    Expr::Call(c)
                        if base_path(&c.func)
                            .is_some_and(|p| p == "drop" || p == "std::mem::drop") =>
                    {
                        c.args.first().and_then(base_path)
                    }
                    _ => None,
                };
                if let Some(variable) = end {
                    let id = manual.remove(&variable).or_else(|| {
                        self.regions
                            .iter()
                            .rev()
                            .find(|(id, kind)| {
                                kind == "transaction"
                                    && id.ends_with(&format!(":manual:{variable}"))
                            })
                            .map(|(id, _)| id.clone())
                    });
                    if let Some(id) = id {
                        self.regions.retain(|(active, _)| active != &id);
                        if matches!(unwrap(expr), Expr::MethodCall(c) if c.method == "rollback") {
                            self.regions.push((id, "rollback".into()));
                        }
                    }
                }
            }
        }
        self.regions = inherited_regions;
        self.imports.pop();
        self.http_bindings.pop();
        self.locals.pop();
        self.strings.pop();
    }
    fn visit_local(&mut self, l: &'ast Local) {
        syn::visit::visit_local(self, l);
        let (ident, ty) = match &l.pat {
            Pat::Ident(i) => (
                Some(i.ident.to_string()),
                l.init.as_ref().and_then(|i| self.infer(&i.expr)),
            ),
            Pat::Type(t) => {
                let n = if let Pat::Ident(i) = t.pat.as_ref() {
                    Some(i.ident.to_string())
                } else {
                    None
                };
                (
                    n,
                    l.init
                        .as_ref()
                        .and_then(|i| self.infer(&i.expr))
                        .filter(|p| self.functions.contains_key(p))
                        .or_else(|| type_path(&t.ty).and_then(|p| self.resolve(&p))),
                )
            }
            _ => (None, None),
        };
        if let Some(ident) = ident {
            if self.source.outgoing_http {
                let chain = l
                    .init
                    .as_ref()
                    .map(|i| self.http_chain(&i.expr))
                    .unwrap_or_default();
                self.http_bindings
                    .last_mut()
                    .unwrap()
                    .insert(ident.clone(), chain);
            }
            let values = l
                .init
                .as_ref()
                .and_then(|i| self.string_values(&i.expr))
                .unwrap_or_default();
            self.strings
                .last_mut()
                .unwrap()
                .insert(ident.clone(), values);
            self.locals
                .last_mut()
                .unwrap()
                .insert(ident, ty.unwrap_or_else(|| "<unknown>".into()));
        }
    }
    fn visit_expr_closure(&mut self, c: &'ast ExprClosure) {
        let original = self.bindings();
        let mut scope = BTreeMap::new();
        for pattern in &c.inputs {
            if let Some(id) = bound_identifier(pattern) {
                let ty = if let Pat::Type(t) = pattern {
                    type_path(return_inner(&t.ty)).and_then(|p| self.resolve(&p))
                } else {
                    None
                };
                scope.insert(id, ty.unwrap_or_else(|| "<unknown>".into()));
            }
        }
        self.http_bindings
            .push(scope.keys().map(|k| (k.clone(), vec![])).collect());
        self.strings
            .push(scope.keys().map(|k| (k.clone(), BTreeSet::new())).collect());
        self.locals.push(scope);
        self.visit_expr(&c.body);
        self.http_bindings.pop();
        self.locals.pop();
        self.strings.pop();
        // A callback body may run later or never; its mutations are not unconditional.
        self.merge_bindings(original);
    }
    fn visit_expr_if(&mut self, i: &'ast ExprIf) {
        self.visit_expr(&i.cond);
        let original = self.bindings();
        self.visit_block(&i.then_branch);
        let left = self.bindings();
        self.restore_bindings(original);
        if let Some((_, expr)) = &i.else_branch {
            self.visit_expr(expr);
        }
        self.merge_bindings(left);
    }
    fn visit_expr_match(&mut self, expression: &'ast ExprMatch) {
        self.visit_expr(&expression.expr);
        let original = self.bindings();
        let mut merged = None;
        for arm in &expression.arms {
            self.restore_bindings(original.clone());
            // Pattern bindings shadow outer variables for this arm only.
            #[derive(Default)]
            struct Names(BTreeMap<String, String>);
            impl<'ast> Visit<'ast> for Names {
                fn visit_pat_ident(&mut self, p: &'ast PatIdent) {
                    self.0.insert(p.ident.to_string(), "<unknown>".into());
                    syn::visit::visit_pat_ident(self, p);
                }
            }
            let mut names = Names::default();
            names.visit_pat(&arm.pat);
            self.strings.push(
                names
                    .0
                    .keys()
                    .map(|key| (key.clone(), BTreeSet::new()))
                    .collect(),
            );
            self.http_bindings
                .push(names.0.keys().map(|key| (key.clone(), vec![])).collect());
            self.locals.push(names.0);
            if let Some((_, guard)) = &arm.guard {
                self.visit_expr(guard);
            }
            self.visit_expr(&arm.body);
            self.locals.pop();
            self.strings.pop();
            self.http_bindings.pop();
            if let Some(previous) = merged {
                self.merge_bindings(previous);
            }
            merged = Some(self.bindings());
        }
        if let Some(merged) = merged {
            self.restore_bindings(merged);
        } else {
            self.restore_bindings(original);
        }
    }
    fn visit_expr_assign(&mut self, a: &'ast ExprAssign) {
        syn::visit::visit_expr_assign(self, a);
        if self.source.outgoing_http {
            let key = match unwrap(&a.left) {
                Expr::Path(p) => Some(path_string(&p.path)),
                Expr::Field(_) => Some(effects::text(unwrap(&a.left))),
                _ => None,
            };
            if let Some(key) = key {
                let chain = self.http_chain(&a.right);
                if let Some(scope) = self
                    .http_bindings
                    .iter_mut()
                    .rev()
                    .find(|s| s.contains_key(&key))
                {
                    scope.insert(key, chain);
                } else if let Some(scope) = self.http_bindings.last_mut() {
                    scope.insert(key, chain);
                }
            }
        }
        if let Expr::Path(p) = a.left.as_ref() {
            let key = path_string(&p.path);
            let value = self.infer(&a.right).unwrap_or_else(|| "<unknown>".into());
            let values = self.string_values(&a.right).unwrap_or_default();
            if let Some(scope) = self.strings.iter_mut().rev().find(|s| s.contains_key(&key)) {
                scope.insert(key.clone(), values);
            }
            if let Some(scope) = self.locals.iter_mut().rev().find(|s| s.contains_key(&key)) {
                scope.insert(key, value);
            }
        }
    }
    fn visit_expr_call(&mut self, c: &'ast ExprCall) {
        let expr = Expr::Call(c.clone());
        let path = base_path(&c.func)
            .and_then(|p| {
                if let Some(target)=self.local(&p) {
                    if target=="<closure>" {return None;}
                    if self.functions.contains_key(&target) { return Some(target); }
                    self.diagnostics.push(json!({"code":"unresolved_dynamic_call","subject":self.symbol,"line":c.span().start().line,"message":"Callable value has no unique source target."}));
                    return None;
                }
                if self
                        .callable
                        .function
                        .item
                        .sig
                        .generics
                        .type_params()
                        .any(|t| p.split("::").next() == Some(&t.ident.to_string()))
                {
                    None
                } else {
                    self.resolve(&p)
                }
            })
            .unwrap_or_default();
        let method = name(&path);
        if self.functions.contains_key(&path) {
            self.connect(&fn_id(&path), method, "calls");
        }
        if let Some((owner, method)) = path.rsplit_once("::") {
            self.query(owner, method, c.span());
        }
        self.effect(&path, method, c.args.iter().collect(), &expr);
        let region = if self.source.transactions
            && path.starts_with("laravel::db::")
            && ["transaction", "transaction_with_attempts"].contains(&method)
        {
            Some("transaction")
        } else if path.starts_with("laravel::queue") && ["chain", "batch"].contains(&method) {
            let id = format!(
                "{}:{}:{}",
                self.symbol,
                c.span().start().line,
                c.span().start().column
            );
            self.record_job_group(&expr, method, &id);
            (!c.args.is_empty()).then_some(method)
        } else {
            None
        };
        if let Some(kind) = region {
            self.regions.push((
                format!(
                    "{}:{}:{}",
                    self.symbol,
                    c.span().start().line,
                    c.span().start().column
                ),
                kind.into(),
            ));
        }
        for arg in &c.args {
            if let Expr::Path(p) = unwrap(arg)
                && let Some(target) = self
                    .local(&path_string(&p.path))
                    .or_else(|| self.resolve(&path_string(&p.path)))
                && self.functions.contains_key(&target)
            {
                self.connect(&fn_id(&target), "callback", "callback");
            }
        }
        syn::visit::visit_expr_call(self, c);
        if region.is_some() {
            self.regions.pop();
        }
    }
    fn visit_expr_method_call(&mut self, c: &'ast ExprMethodCall) {
        let transaction = self.source.transactions
            && ["transaction", "transaction_with_attempts"]
                .contains(&c.method.to_string().as_str())
            && self
                .infer(&c.receiver)
                .is_some_and(|p| p == "laravel::db" || p.starts_with("laravel::db::"));
        let group = if transaction {
            Some("transaction")
        } else {
            base_path(&c.receiver)
                .and_then(|p| self.resolve(&p))
                .and_then(|p| match p.as_str() {
                    "laravel::queue::chain" => Some("chain"),
                    "laravel::queue::batch" => Some("batch"),
                    _ => None,
                })
        };
        if let Some(kind) = group {
            if kind != "transaction" {
                let id = format!(
                    "{}:{}:{}",
                    self.symbol,
                    c.span().start().line,
                    c.span().start().column
                );
                self.record_job_group(&Expr::MethodCall(c.clone()), kind, &id);
            }
            self.regions.push((
                format!(
                    "{}:{}:{}",
                    self.symbol,
                    c.span().start().line,
                    c.span().start().column
                ),
                kind.into(),
            ));
        }
        let method = c.method.to_string();
        if let Some(owner) = self.infer(&c.receiver) {
            let symbol = format!("{owner}::{method}");
            if self.functions.contains_key(&symbol) {
                self.connect(&fn_id(&symbol), &method, "calls");
            }
            if self.types.get(&owner).is_some_and(|t| t.3 == "trait") {
                let mut candidates = BTreeSet::new();
                for (item, module, _) in &self.source.items {
                    if let Item::Impl(i) = item
                        && !has_cfg(&i.attrs)
                        && let Some((_, trait_path, _)) = &i.trait_
                        && self
                            .source
                            .resolve(module, &path_string(trait_path))
                            .as_deref()
                            == Some(&owner)
                        && let Some(target) =
                            type_path(&i.self_ty).and_then(|p| self.source.resolve(module, &p))
                    {
                        let symbol = format!("{target}::{method}");
                        if self.functions.contains_key(&symbol) {
                            candidates.insert(symbol);
                        }
                    }
                }
                for candidate in &candidates {
                    self.connect(&fn_id(candidate), "may call", "possible-call");
                }
                self.diagnostics.push(json!({"code":"dynamic_dispatch_candidates","subject":self.symbol,"line":c.span().start().line,"trait":owner,"candidates":candidates,"message":"Source implementations are possible targets, not a proven runtime selection; external implementations may exist."}));
            }
            self.query(&owner, &method, c.span());
        }
        for arg in &c.args {
            if let Expr::Path(p) = unwrap(arg)
                && let Some(target) = self
                    .local(&path_string(&p.path))
                    .or_else(|| self.resolve(&path_string(&p.path)))
                && self.functions.contains_key(&target)
            {
                self.connect(&fn_id(&target), "callback", "callback");
            }
        }
        let path = self
            .infer(&c.receiver)
            .or_else(|| base_path(&c.receiver).and_then(|p| self.resolve(&p)))
            .unwrap_or_default();
        if self.source.outgoing_http
            && ["curl::easy::Easy", "curl::easy::Easy2"].contains(&path.as_str())
            && [
                "url",
                "timeout",
                "post",
                "get",
                "upload",
                "nobody",
                "custom_request",
                "reset",
            ]
            .contains(&method.as_str())
        {
            let key = match unwrap(&c.receiver) {
                Expr::Path(p) => Some(path_string(&p.path)),
                Expr::Field(_) => Some(effects::text(unwrap(&c.receiver))),
                _ => None,
            };
            if let Some(key) = key {
                let chain = if method == "reset" {
                    vec![]
                } else {
                    self.http_chain(&Expr::MethodCall(c.clone()))
                };
                if let Some(scope) = self
                    .http_bindings
                    .iter_mut()
                    .rev()
                    .find(|s| s.contains_key(&key))
                {
                    scope.insert(key, chain);
                } else if let Some(scope) = self.http_bindings.last_mut() {
                    scope.insert(key, chain);
                }
            }
        }
        self.effect(
            &path,
            &method,
            c.args.iter().collect(),
            &Expr::MethodCall(c.clone()),
        );
        syn::visit::visit_expr_method_call(self, c);
        if group.is_some() {
            self.regions.pop();
        }
    }
    fn visit_expr_path(&mut self, p: &'ast ExprPath) {
        syn::visit::visit_expr_path(self, p);
    }
    fn visit_expr_struct(&mut self, s: &'ast ExprStruct) {
        if let Some(symbol) = self.resolve(&path_string(&s.path))
            && self.types.contains_key(&symbol)
        {
            self.connect(&type_id(&symbol, &self.source.models), "constructs", "uses");
        }
        syn::visit::visit_expr_struct(self, s);
    }
    fn visit_type_path(&mut self, p: &'ast TypePath) {
        if let Some(symbol) = self.resolve(&path_string(&p.path))
            && self.types.contains_key(&symbol)
        {
            self.connect(&type_id(&symbol, &self.source.models), "type", "uses");
        }
        syn::visit::visit_type_path(self, p);
    }
    fn visit_expr_for_loop(&mut self, e: &'ast ExprForLoop) {
        // Constructing the iterator happens once, outside the loop body.
        self.visit_expr(&e.expr);
        let mut ty = self.infer(&e.expr);
        if let Expr::Path(path) = unwrap(&e.expr) {
            let name = path_string(&path.path);
            for parameter in &self.callable.function.item.sig.inputs {
                if let FnArg::Typed(p) = parameter
                    && bound_identifier(&p.pat).as_deref() == Some(&name)
                {
                    let mut inner = p.ty.as_ref();
                    while let Type::Reference(r) = inner {
                        inner = &r.elem;
                    }
                    let item = match inner {
                        Type::Path(p) => first_type(&p.path),
                        Type::Array(a) => Some(a.elem.as_ref()),
                        Type::Slice(a) => Some(a.elem.as_ref()),
                        _ => None,
                    };
                    if let Some(item) = item {
                        ty = type_path(return_inner(item)).and_then(|p| self.resolve(&p));
                    }
                }
            }
        }
        let mut scope = BTreeMap::new();
        if let Some(name) = bound_identifier(&e.pat) {
            scope.insert(name, ty.unwrap_or_default());
        }
        let original = self.bindings();
        self.http_bindings
            .push(scope.keys().map(|key| (key.clone(), vec![])).collect());
        self.strings.push(
            scope
                .keys()
                .map(|key| (key.clone(), BTreeSet::new()))
                .collect(),
        );
        self.locals.push(scope);
        self.loop_depth += 1;
        self.visit_block(&e.body);
        self.loop_depth -= 1;
        self.locals.pop();
        self.strings.pop();
        self.http_bindings.pop();
        self.merge_bindings(original);
    }
    fn visit_expr_loop(&mut self, e: &'ast ExprLoop) {
        self.loop_depth += 1;
        self.visit_block(&e.body);
        self.loop_depth -= 1;
    }
    fn visit_expr_while(&mut self, e: &'ast ExprWhile) {
        self.visit_expr(&e.cond);
        let original = self.bindings();
        self.loop_depth += 1;
        self.visit_block(&e.body);
        self.loop_depth -= 1;
        self.merge_bindings(original);
    }
    fn visit_macro(&mut self, m: &'ast Macro) {
        let path = self.resolve(&path_string(&m.path)).unwrap_or_default();
        let mut adapted = m.clone();
        if self
            .source
            .resolve(&self.callable.function.module, &path_string(&m.path))
            .as_deref()
            != Some(&path)
            && let Ok(p) = syn::parse_str::<syn::Path>(&path)
        {
            adapted.path = p;
        }

        if path.starts_with("laravel::model::")
            && ["create", "update", "delete"].contains(&name(&path))
        {
            if let Ok(structure) = syn::parse2::<ExprStruct>(m.tokens.clone()) {
                let raw = path_string(&structure.path);
                let owner = self.local(&raw).or_else(|| self.resolve(&raw));
                if let Some(owner) = owner {
                    self.query(&owner, name(&path), m.span());
                }
                // Field values may call helpers or construct related models.
                for field in &structure.fields {
                    self.visit_expr(&field.expr);
                }
            } else {
                self.diagnostics.push(json!({"code":"unresolved_model_macro","subject":self.symbol,"message":format!("{} target is not a supported struct expression",name(&path)),"line":m.span().start().line}));
            }
        } else if path.starts_with("laravel::db::")
            && ["query", "statement", "select", "scalar"].contains(&name(&path))
        {
            if let Some(proc_macro2::TokenTree::Literal(lit)) = m.tokens.clone().into_iter().next()
                && let Ok(lit) = syn::parse_str::<LitStr>(&lit.to_string())
            {
                let sql = lit.value();
                let words: Vec<_> = sql.split_whitespace().collect();
                let operation = words.first().copied().unwrap_or("").to_uppercase();
                let table = words
                    .windows(2)
                    .find(|p| ["FROM", "INTO", "UPDATE"].contains(&p[0].to_uppercase().as_str()))
                    .map(|p| p[1].trim_matches('`'))
                    .unwrap_or("");
                self.queries.push(
                    json!({"type":"raw","model":"","table":table,"operation":operation,"sql":sql}),
                );
                self.mark_query(m.span());
            }
            if let Ok(Some(args)) = self
                .source
                .macro_expressions(&self.callable.function.module, &adapted)
            {
                for arg in &args {
                    self.visit_expr(arg);
                }
            }
        } else {
            if self.macro_depth >= 16 {
                self.diagnostics.push(json!({"code":"macro_expansion_limit","subject":self.symbol,"line":m.span().start().line,"message":"Syntax macro expansion stopped at depth 16."}));
                return;
            }
            match self.source.macro_expressions(&self.callable.function.module,&adapted) {
                Ok(Some(expressions))=>{
                    self.macro_depth+=1;
                    for expr in &expressions {self.visit_expr(expr);}
                    self.macro_depth-=1;
                }
                result=>self.diagnostics.push(json!({"code":"opaque_macro","subject":self.symbol,"message":match result {Err(e)=>e,_=>format!("Macro {} has no supported source expansion",path_string(&m.path))},"line":m.span().start().line})),
            }
        }
    }
}

pub(super) fn bound_identifier(pattern: &Pat) -> Option<String> {
    match pattern {
        Pat::Ident(p) => Some(p.ident.to_string()),
        Pat::TupleStruct(p) if p.elems.len() == 1 => bound_identifier(&p.elems[0]),
        Pat::Reference(p) => bound_identifier(&p.pat),
        Pat::Type(p) => bound_identifier(&p.pat),
        _ => None,
    }
}
