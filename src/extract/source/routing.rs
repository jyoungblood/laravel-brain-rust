//! Conservative syntax extraction: declarations, never compiled application execution.
use super::*;

#[derive(Clone, Default)]
struct Context {
    prefix: String,
    literals: BTreeMap<String, String>,
    domain: Option<String>,
    middleware: Vec<String>,
    excluded_middleware: Vec<String>,
}
fn literal(expr: &Expr) -> Option<String> {
    if let Expr::Lit(ExprLit {
        lit: Lit::Str(value),
        ..
    }) = expr
    {
        Some(value.value())
    } else {
        None
    }
}
fn router_name(source: &Source, function: &Function) -> Option<String> {
    function.item.sig.inputs.iter().find_map(|arg| {
        let FnArg::Typed(arg) = arg else { return None };
        let Type::Reference(reference) = arg.ty.as_ref() else {
            return None;
        };
        let Type::Path(ty) = reference.elem.as_ref() else {
            return None;
        };
        let Pat::Ident(name) = arg.pat.as_ref() else {
            return None;
        };
        (source
            .resolve(&function.module, &path_string(&ty.path))
            .as_deref()
            == Some("laravel::routing::Router"))
        .then(|| name.ident.to_string())
    })
}
fn joined(prefix: &str, uri: &str) -> String {
    let path = format!(
        "{}/{}",
        prefix.trim_end_matches('/'),
        uri.trim_start_matches('/')
    );
    let path = path.trim_matches('/');
    if path.is_empty() {
        "/".into()
    } else {
        format!("/{path}")
    }
}

impl Source {
    pub fn add_source_routes(&self, graph: &mut Graph) {
        let functions: BTreeSet<_> = self
            .functions
            .iter()
            .filter(|(_, f)| router_name(self, f).is_some())
            .map(|(name, _)| name.clone())
            .collect();
        // Follow delegated route functions in their parent's group context, not a second time at root.
        struct Calls<'a> {
            source: &'a Source,
            module: &'a str,
            called: &'a mut BTreeSet<String>,
        }
        impl<'ast> Visit<'ast> for Calls<'_> {
            fn visit_expr_path(&mut self, path: &'ast ExprPath) {
                if let Some(name) = self.source.resolve(self.module, &path_string(&path.path)) {
                    self.called.insert(name);
                }
            }
        }
        let mut called = BTreeSet::new();
        for name in &functions {
            let function = &self.functions[name];
            Calls {
                source: self,
                module: &function.module,
                called: &mut called,
            }
            .visit_block(&function.item.block);
        }
        let mut visited = BTreeSet::new();
        // Read framework mounts before unmounted Router functions, preserving the
        // middleware group and API prefix inherited by delegated route files.
        struct Inline<'a> {
            source: &'a Source,
            function: &'a Function,
            graph: &'a mut Graph,
            visited: &'a mut BTreeSet<String>,
        }
        impl<'ast> Visit<'ast> for Inline<'_> {
            fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
                if call.method == "with_routing"
                    && let Some(Expr::Closure(c)) = call.args.first()
                    && let Some(Pat::Ident(arg)) = c.inputs.first()
                {
                    struct Mounts {
                        receiver: String,
                        api_prefix: Option<String>,
                        callbacks: Vec<(String, Expr)>,
                    }
                    impl<'ast> Visit<'ast> for Mounts {
                        fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
                            // Process chained registrations in source order.
                            self.visit_expr(&call.receiver);
                            if effects::base_path(&call.receiver).as_deref() == Some(&self.receiver)
                                && let Some(callback) = call.args.first()
                            {
                                let method = call.method.to_string();
                                if method == "api_prefix" {
                                    self.api_prefix = literal(callback);
                                }
                                if ["web", "api", "routes"].contains(&method.as_str()) {
                                    self.callbacks.push((method, callback.clone()));
                                }
                            }
                        }
                    }
                    let mut mounts = Mounts {
                        receiver: arg.ident.to_string(),
                        api_prefix: Some("/api".into()),
                        callbacks: vec![],
                    };
                    mounts.visit_expr(&c.body);
                    for (kind, callback) in mounts.callbacks {
                        let mut context = Context::default();
                        if kind != "routes" {
                            context.middleware.push(kind.clone());
                        }
                        if kind == "api" {
                            let Some(prefix) = &mounts.api_prefix else {
                                self.graph.notice(
                                    "dynamic_api_prefix",
                                    &self.function.module,
                                    "Computed API prefix cannot be resolved statically.",
                                    Some(location(&self.function.file, call.span())),
                                );
                                continue;
                            };
                            context.prefix = prefix.clone();
                        }
                        self.source.route_callback(
                            &callback,
                            self.function,
                            &context,
                            self.graph,
                            self.visited,
                        );
                    }
                    self.visit_expr(&call.receiver);
                    return;
                }
                if call.method == "routes"
                    && let Some(callback) = call.args.first()
                {
                    self.source.route_callback(
                        callback,
                        self.function,
                        &Context::default(),
                        self.graph,
                        self.visited,
                    );
                }
                syn::visit::visit_expr_method_call(self, call);
            }
        }
        for function in self
            .functions
            .values()
            .filter(|f| router_name(self, f).is_none())
        {
            Inline {
                source: self,
                function,
                graph,
                visited: &mut visited,
            }
            .visit_block(&function.item.block);
        }
        for name in functions.difference(&called) {
            if !visited.contains(name) {
                self.route_function(
                    name,
                    &Context::default(),
                    graph,
                    &mut BTreeSet::new(),
                    &mut visited,
                );
            }
        }
        for name in functions.difference(&visited) {
            graph.notice("unresolved_route_function", name, "Route function has no resolvable source entry (possibly recursive); its declarations were not expanded.", None);
        }
        self.apply_middleware_configuration(graph);
        graph.notice("source_routes", "project", "Routes are source declarations, not confirmed runtime registrations. Dynamic paths, macros, conditional branches and unsupported router methods are reported rather than executed.", None);
    }

    fn apply_middleware_configuration(&self, graph: &mut Graph) {
        struct Config<'a> {
            source: &'a Source,
            function: &'a Function,
            groups: &'a mut BTreeMap<String, Vec<String>>,
        }
        impl Config<'_> {
            fn framework_builder(&self, expr: &Expr) -> bool {
                match expr {
                    Expr::MethodCall(call) => self.framework_builder(&call.receiver),
                    Expr::Call(call) => {
                        if let Expr::Path(path) = call.func.as_ref() {
                            matches!(
                                self.source
                                    .resolve(&self.function.module, &path_string(&path.path))
                                    .as_deref(),
                                Some(
                                    "laravel::Application::configure"
                                        | "laravel::foundation::Application::configure"
                                )
                            )
                        } else {
                            false
                        }
                    }
                    Expr::Paren(p) => self.framework_builder(&p.expr),
                    _ => false,
                }
            }
            fn body(&mut self, expr: &Expr, binding: &str, group: &str) {
                match expr {
                    Expr::Block(block) => {
                        for statement in &block.block.stmts {
                            if let Stmt::Expr(expr, _) = statement {
                                self.body(expr, binding, group);
                            }
                        }
                    }
                    Expr::MethodCall(call) => {
                        self.body(&call.receiver, binding, group);
                        let mut root = call.receiver.as_ref();
                        while let Expr::MethodCall(inner) = root {
                            root = &inner.receiver;
                        }
                        if !matches!(root, Expr::Path(p) if p.path.is_ident(binding)) {
                            return;
                        }
                        match call.method.to_string().as_str() {
                            "web" | "api" => {
                                if let Some(Expr::Closure(closure)) = call.args.first()
                                    && let Some(Pat::Ident(arg)) = closure.inputs.first()
                                {
                                    self.body(
                                        &closure.body,
                                        &arg.ident.to_string(),
                                        &call.method.to_string(),
                                    );
                                }
                            }
                            "remove" => {
                                let excluded = self.source.excluded_middleware(call, self.function);
                                for (name, members) in self.groups.iter_mut() {
                                    if group == "global" || name == group {
                                        members.retain(|m| {
                                            !excluded.iter().any(|excluded| {
                                                m == excluded
                                                    || m.strip_prefix(excluded).is_some_and(
                                                        |tail| {
                                                            tail.starts_with(':')
                                                                && !tail.starts_with("::")
                                                        },
                                                    )
                                            })
                                        });
                                    }
                                }
                            }
                            "append" | "prepend" => {
                                let mut values = call
                                    .args
                                    .iter()
                                    .flat_map(|arg| {
                                        self.source.middleware_names(
                                            arg,
                                            self.function,
                                            &mut BTreeSet::new(),
                                        )
                                    })
                                    .collect::<Vec<_>>();
                                let members = self.groups.entry(group.into()).or_default();
                                if call.method == "prepend" {
                                    values.append(members);
                                    *members = values;
                                } else {
                                    members.extend(values);
                                }
                            }
                            _ => {}
                        }
                    }
                    _ => {}
                }
            }
        }
        impl<'ast> Visit<'ast> for Config<'_> {
            fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
                if call.method == "with_middleware"
                    && !has_cfg(&call.attrs)
                    && self.framework_builder(&call.receiver)
                    && let Some(Expr::Closure(closure)) = call.args.first()
                    && let Some(Pat::Ident(arg)) = closure.inputs.first()
                {
                    self.body(&closure.body, &arg.ident.to_string(), "global");
                }
                syn::visit::visit_expr_method_call(self, call);
            }
        }
        let mut groups = BTreeMap::new();
        for function in self.functions.values().filter(|f| !has_cfg(&f.item.attrs)) {
            Config {
                source: self,
                function,
                groups: &mut groups,
            }
            .visit_block(&function.item.block);
        }
        for node in &mut graph.nodes {
            if let Some(route) = &mut node.route {
                let mut members = groups.get("global").cloned().unwrap_or_default();
                for middleware in &route.middleware {
                    let expanded = std::iter::once(middleware)
                        .chain(groups.get(middleware).into_iter().flatten());
                    members.extend(
                        expanded
                            .filter(|m| {
                                !route.excluded_middleware.iter().any(|excluded| {
                                    *m == excluded
                                        || m.strip_prefix(excluded).is_some_and(|tail| {
                                            tail.starts_with(':') && !tail.starts_with("::")
                                        })
                                })
                            })
                            .cloned(),
                    );
                }
                route.middleware = members;
            }
        }
    }

    fn route_callback(
        &self,
        callback: &Expr,
        function: &Function,
        context: &Context,
        graph: &mut Graph,
        visited: &mut BTreeSet<String>,
    ) {
        match callback {
            Expr::Path(path) => {
                if let Some(name) = self.resolve(&function.module, &path_string(&path.path)) {
                    self.route_function(&name, context, graph, &mut BTreeSet::new(), visited);
                }
            }
            Expr::Closure(c) => {
                if let Some(Pat::Ident(arg)) = c.inputs.first() {
                    self.route_expr(
                        &c.body,
                        function,
                        &arg.ident.to_string(),
                        context,
                        graph,
                        &mut BTreeSet::new(),
                        visited,
                    );
                }
            }
            _ => graph.notice(
                "unsupported_route_mount",
                &function.module,
                "Route mount callback is not a function or closure.",
                Some(location(&function.file, callback.span())),
            ),
        }
    }

    fn route_function(
        &self,
        name: &str,
        context: &Context,
        graph: &mut Graph,
        stack: &mut BTreeSet<String>,
        visited: &mut BTreeSet<String>,
    ) {
        let Some(function) = self.functions.get(name) else {
            return;
        };
        let Some(router) = router_name(self, function) else {
            return;
        };
        if !stack.insert(name.into()) {
            graph.notice(
                "recursive_routes",
                name,
                "Recursive route registration is not expanded.",
                None,
            );
            return;
        }
        visited.insert(name.into());
        self.route_block(
            &function.item.block,
            function,
            &router,
            context,
            graph,
            stack,
            visited,
        );
        stack.remove(name);
    }

    #[allow(clippy::too_many_arguments)]
    fn route_block(
        &self,
        block: &Block,
        function: &Function,
        router: &str,
        context: &Context,
        graph: &mut Graph,
        stack: &mut BTreeSet<String>,
        visited: &mut BTreeSet<String>,
    ) {
        for statement in &block.stmts {
            match statement {
                Stmt::Expr(expr, _) => {
                    self.route_expr(expr, function, router, context, graph, stack, visited)
                }
                Stmt::Macro(mac) => self.route_expr(
                    &Expr::Macro(ExprMacro {
                        attrs: mac.attrs.clone(),
                        mac: mac.mac.clone(),
                    }),
                    function,
                    router,
                    context,
                    graph,
                    stack,
                    visited,
                ),
                Stmt::Local(local) => graph.notice(
                    "dynamic_route_source",
                    &function.module,
                    "Local router bindings are not evaluated by the source scanner.",
                    Some(location(&function.file, local.span())),
                ),
                _ => {}
            }
        }
    }

    fn middleware_names(
        &self,
        expr: &Expr,
        function: &Function,
        seen: &mut BTreeSet<String>,
    ) -> Vec<String> {
        match expr {
            Expr::Tuple(tuple) => tuple
                .elems
                .iter()
                .flat_map(|e| self.middleware_names(e, function, seen))
                .collect(),
            Expr::Paren(p) => self.middleware_names(&p.expr, function, seen),
            Expr::Call(call) => {
                if let Expr::Path(p) = call.func.as_ref()
                    && let Some(symbol) = self.resolve(&function.module, &path_string(&p.path))
                {
                    if let Some(factory) = self.functions.get(&symbol)
                        && let ReturnType::Type(_, ty) = &factory.item.sig.output
                        && let Type::Path(p) = ty.as_ref()
                        && self
                            .resolve(&factory.module, &path_string(&p.path))
                            .as_deref()
                            == Some("laravel::http::MiddlewareGroup")
                    {
                        if !seen.insert(symbol.clone()) {
                            return vec![];
                        }
                        let mut out = vec![symbol.clone()];
                        if let Some(Stmt::Expr(expr, _)) = factory.item.block.stmts.last() {
                            let expr = if let Expr::Return(ret) = expr {
                                ret.expr.as_deref().unwrap_or(expr)
                            } else {
                                expr
                            };
                            out.extend(self.middleware_names(expr, factory, seen));
                        }
                        seen.remove(&symbol);
                        return out;
                    }
                    if [
                        "laravel::http::MiddlewareGroup::new",
                        "laravel::http::MiddlewareGroup::default",
                    ]
                    .contains(&symbol.as_str())
                    {
                        return vec![];
                    }
                }
                vec![self.middleware_name(expr, function)]
            }
            Expr::MethodCall(call) if call.method == "with" => {
                let mut out = self.middleware_names(&call.receiver, function, seen);
                for arg in &call.args {
                    out.extend(self.middleware_names(arg, function, seen));
                }
                out
            }
            _ => vec![self.middleware_name(expr, function)],
        }
    }
    fn middleware_name(&self, expr: &Expr, function: &Function) -> String {
        match expr {
            Expr::Path(p) => self
                .resolve(&function.module, &path_string(&p.path))
                .unwrap_or_else(|| p.to_token_stream().to_string()),
            Expr::Call(c) => {
                let path = self.middleware_name(&c.func, function);
                if let Some((owner, constructor)) = path.rsplit_once("::")
                    && [
                        "laravel::http::middleware::Throttle",
                        "laravel::http::middleware::ThrottleRequests",
                    ]
                    .contains(&owner)
                {
                    return format!(
                        "{owner}:{constructor}({})",
                        c.args
                            .iter()
                            .map(|arg| arg.to_token_stream().to_string())
                            .collect::<Vec<_>>()
                            .join(", ")
                    );
                }
                path.strip_suffix("::new")
                    .or_else(|| path.strip_suffix("::default"))
                    .map(str::to_owned)
                    .unwrap_or(path)
            }
            Expr::MethodCall(c) => {
                let name = self.middleware_name(&c.receiver, function);
                if name == "laravel::auth::Authenticate::via" && c.method == "optional" {
                    return format!("{name}::optional");
                }
                name
            }
            Expr::Lit(ExprLit {
                lit: Lit::Str(s), ..
            }) => s.value(),
            _ => expr.to_token_stream().to_string(),
        }
    }
    fn excluded_middleware(&self, call: &ExprMethodCall, function: &Function) -> Vec<String> {
        let mut out = call
            .args
            .iter()
            .map(|arg| self.middleware_name(arg, function))
            .collect::<Vec<_>>();
        if let Some(arguments) = &call.turbofish {
            for arg in &arguments.args {
                if let GenericArgument::Type(Type::Path(path)) = arg
                    && let Some(symbol) = self.resolve(&function.module, &path_string(&path.path))
                {
                    out.push(symbol);
                }
            }
        }
        out
    }
    fn route_context(
        &self,
        expr: &Expr,
        function: &Function,
        router: &str,
        context: &Context,
    ) -> Option<Context> {
        match expr {
            Expr::Path(path) if path.path.is_ident(router) => Some(context.clone()),
            Expr::MethodCall(call) if !has_cfg(&call.attrs) => {
                let mut next = self.route_context(&call.receiver, function, router, context)?;
                if call.method == "precognitive" && call.args.is_empty() {
                    return Some(next);
                }
                if call.method == "without_middleware" {
                    next.excluded_middleware
                        .extend(self.excluded_middleware(call, function));
                    return Some(next);
                }
                let value = call.args.first()?;
                match call.method.to_string().as_str() {
                    "prefix" => next.prefix = joined(&next.prefix, &literal(value)?),
                    "domain" => next.domain = Some(literal(value)?),
                    "middleware" => {
                        next.middleware.extend(self.middleware_names(
                            value,
                            function,
                            &mut BTreeSet::new(),
                        ));
                    }
                    "without_middleware" => next
                        .excluded_middleware
                        .push(self.middleware_name(value, function)),
                    _ => return None,
                }
                Some(next)
            }
            _ => None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn route_expr(
        &self,
        expr: &Expr,
        function: &Function,
        router: &str,
        context: &Context,
        graph: &mut Graph,
        stack: &mut BTreeSet<String>,
        visited: &mut BTreeSet<String>,
    ) {
        let unsupported = |graph: &mut Graph| {
            graph.notice(
                "unsupported_route_source",
                &function.module,
                "Dynamic, conditional or unsupported routing syntax was not evaluated.",
                Some(location(&function.file, expr.span())),
            )
        };
        match expr {
            Expr::Macro(mac) if !has_cfg(&mac.attrs) => {
                match self.macro_expressions(&function.module, &mac.mac) {
                    Ok(Some(expressions)) => {
                        for expression in &expressions {
                            self.route_expr(
                                expression, function, router, context, graph, stack, visited,
                            );
                        }
                    }
                    _ => graph.notice(
                        "unsupported_route_macro",
                        &function.module,
                        "Route macro cannot be statically interpreted.",
                        Some(location(&function.file, mac.span())),
                    ),
                }
            }
            Expr::Block(block) if !has_cfg(&block.attrs) => self.route_block(
                &block.block,
                function,
                router,
                context,
                graph,
                stack,
                visited,
            ),
            Expr::ForLoop(loop_) => {
                if let (Pat::Ident(binding), Expr::Array(values)) =
                    (loop_.pat.as_ref(), loop_.expr.as_ref())
                {
                    if values.elems.len() <= 256
                        && values.elems.iter().all(|v| literal(v).is_some())
                    {
                        for value in &values.elems {
                            let mut next = context.clone();
                            next.literals
                                .insert(binding.ident.to_string(), literal(value).unwrap());
                            self.route_block(
                                &loop_.body,
                                function,
                                router,
                                &next,
                                graph,
                                stack,
                                visited,
                            );
                        }
                    } else {
                        unsupported(graph);
                    }
                } else {
                    unsupported(graph);
                }
            }
            Expr::MethodCall(call) if !has_cfg(&call.attrs) => {
                if ["name", "middleware", "without_middleware", "precognitive"]
                    .contains(&call.method.to_string().as_str())
                    && let Expr::MethodCall(inner) = call.receiver.as_ref()
                    && [
                        "get",
                        "post",
                        "put",
                        "patch",
                        "delete",
                        "options",
                        "head",
                        "any",
                        "query",
                        "on",
                        "resource",
                        "redirect",
                        "permanent_redirect",
                        "inertia",
                        "view",
                        "fallback",
                        "precognitive",
                        "without_middleware",
                        "name",
                        "middleware",
                    ]
                    .contains(&inner.method.to_string().as_str())
                {
                    let mut amended = context.clone();
                    if call.method == "name" {
                        graph.notice("unsupported_route_name",&function.module,"The pinned Laravel Rust router identifies routes by handler; this name modifier is not interpreted.",Some(location(&function.file,call.span())));
                    }
                    if call.method == "middleware" {
                        for arg in &call.args {
                            amended.middleware.extend(self.middleware_names(
                                arg,
                                function,
                                &mut BTreeSet::new(),
                            ));
                        }
                    }
                    if call.method == "without_middleware" {
                        amended
                            .excluded_middleware
                            .extend(self.excluded_middleware(call, function));
                    }
                    self.route_expr(
                        &call.receiver,
                        function,
                        router,
                        &amended,
                        graph,
                        stack,
                        visited,
                    );
                    return;
                }
                let Some(next) = self.route_context(&call.receiver, function, router, context)
                else {
                    unsupported(graph);
                    return;
                };
                let method = call.method.to_string();
                // Native Rust's `on` is PHP's match: each verb has its own tab.
                if method == "resource" {
                    let (Some(resource_name), Some(mut builder)) =
                        (call.args.first().and_then(literal), call.args.iter().nth(1))
                    else {
                        unsupported(graph);
                        return;
                    };
                    let mut actions = BTreeMap::new();
                    while let Expr::MethodCall(action) = builder {
                        let key = action.method.to_string();
                        if ![
                            "index", "create", "store", "show", "edit", "update", "destroy",
                        ]
                        .contains(&key.as_str())
                            || action.args.len() != 1
                        {
                            unsupported(graph);
                            return;
                        }
                        // The outermost (last) setter wins, as Resource::action does.
                        actions.entry(key).or_insert_with(|| action.args[0].clone());
                        builder = &action.receiver;
                    }
                    let Expr::Call(constructor) = builder else {
                        unsupported(graph);
                        return;
                    };
                    let Expr::Path(path) = constructor.func.as_ref() else {
                        unsupported(graph);
                        return;
                    };
                    let constructor = self.resolve(&function.module, &path_string(&path.path));
                    if !matches!(
                        constructor.as_deref(),
                        Some(
                            "laravel::routing::Resource::new"
                                | "laravel::routing::Resource::default"
                        )
                    ) {
                        unsupported(graph);
                        return;
                    }
                    let segments: Vec<_> = resource_name.split('.').collect();
                    let mut collection = String::new();
                    for (index, segment) in segments.iter().enumerate() {
                        collection = joined(&collection, segment);
                        if index + 1 < segments.len() {
                            collection.push_str(&format!(
                                "/{{{}}}",
                                pluralizer::pluralize(segment, 1, false)
                            ));
                        }
                    }
                    let parameter =
                        pluralizer::pluralize(segments.last().copied().unwrap_or(""), 1, false);
                    let member = format!("{collection}/{{{parameter}}}");
                    for (action, handler) in actions {
                        let (verbs, uri): (&[&str], String) = match action.as_str() {
                            "index" => (&["get"], collection.clone()),
                            "create" => (&["get"], format!("{collection}/create")),
                            "store" => (&["post"], collection.clone()),
                            "show" => (&["get"], member.clone()),
                            "edit" => (&["get"], format!("{member}/edit")),
                            "update" => (&["put", "patch"], member.clone()),
                            "destroy" => (&["delete"], member.clone()),
                            _ => unreachable!(),
                        };
                        for verb in verbs {
                            let mut lowered = call.clone();
                            lowered.method = syn::Ident::new(verb, call.method.span());
                            lowered.args = [
                                Expr::Lit(ExprLit {
                                    attrs: vec![],
                                    lit: Lit::Str(syn::LitStr::new(&uri, call.span())),
                                }),
                                handler.clone(),
                            ]
                            .into_iter()
                            .collect();
                            self.route_expr(
                                &Expr::MethodCall(lowered),
                                function,
                                router,
                                context,
                                graph,
                                stack,
                                visited,
                            );
                        }
                    }
                    return;
                }
                if method == "on" {
                    let Some(Expr::Reference(reference)) = call.args.first() else {
                        unsupported(graph);
                        return;
                    };
                    let Expr::Array(array) = reference.expr.as_ref() else {
                        unsupported(graph);
                        return;
                    };
                    let mut verbs = Vec::new();
                    for value in &array.elems {
                        let Expr::Path(path) = value else {
                            unsupported(graph);
                            return;
                        };
                        let Some(symbol) = self.resolve(&function.module, &path_string(&path.path))
                        else {
                            unsupported(graph);
                            return;
                        };
                        let Some(verb) = symbol.strip_prefix("laravel::http::Method::") else {
                            unsupported(graph);
                            return;
                        };
                        if ![
                            "GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS", "TRACE",
                            "CONNECT",
                        ]
                        .contains(&verb)
                        {
                            unsupported(graph);
                            return;
                        }
                        if !verbs.contains(&verb.to_owned()) {
                            verbs.push(verb.to_owned());
                        }
                    }
                    if verbs.is_empty() || call.args.len() != 3 {
                        unsupported(graph);
                        return;
                    }
                    for verb in &verbs {
                        if verb == "HEAD" && verbs.len() > 1 {
                            continue;
                        }
                        let mut lowered = call.clone();
                        lowered.method = syn::Ident::new(&verb.to_lowercase(), call.method.span());
                        lowered.args = call.args.iter().skip(1).cloned().collect();
                        self.route_expr(
                            &Expr::MethodCall(lowered),
                            function,
                            router,
                            context,
                            graph,
                            stack,
                            visited,
                        );
                    }
                    return;
                }
                if method == "any" {
                    for verb in ["get", "post", "put", "patch", "delete", "options"] {
                        let mut lowered = call.clone();
                        lowered.method = syn::Ident::new(verb, call.method.span());
                        self.route_expr(
                            &Expr::MethodCall(lowered),
                            function,
                            router,
                            context,
                            graph,
                            stack,
                            visited,
                        );
                    }
                    return;
                }
                if method == "group" {
                    match call.args.first() {
                        Some(Expr::Closure(closure)) => {
                            let Some(Pat::Ident(parameter)) = closure.inputs.first() else {
                                unsupported(graph);
                                return;
                            };
                            let Expr::Block(block) = closure.body.as_ref() else {
                                unsupported(graph);
                                return;
                            };
                            self.route_block(
                                &block.block,
                                function,
                                &parameter.ident.to_string(),
                                &next,
                                graph,
                                stack,
                                visited,
                            );
                        }
                        Some(Expr::Path(path)) => {
                            if let Some(name) = self
                                .resolve(&function.module, &path_string(&path.path))
                                .filter(|name| {
                                    self.functions
                                        .get(name)
                                        .is_some_and(|f| router_name(self, f).is_some())
                                })
                            {
                                self.route_function(&name, &next, graph, stack, visited);
                            } else {
                                unsupported(graph);
                            }
                        }
                        _ => unsupported(graph),
                    }
                    return;
                }
                if ![
                    "get",
                    "post",
                    "put",
                    "patch",
                    "delete",
                    "options",
                    "head",
                    "any",
                    "query",
                    "trace",
                    "connect",
                    "redirect",
                    "permanent_redirect",
                    "inertia",
                    "view",
                    "fallback",
                ]
                .contains(&method.as_str())
                {
                    unsupported(graph);
                    return;
                }
                let uri = if method == "fallback" {
                    Some("/{fallback}".into())
                } else {
                    call.args.first().and_then(|arg| {
                        literal(arg).or_else(|| {
                            if let Expr::Path(p) = arg {
                                next.literals.get(&path_string(&p.path)).cloned()
                            } else {
                                None
                            }
                        })
                    })
                };
                let Some(uri) = uri else {
                    unsupported(graph);
                    return;
                };
                let Some(handler) = call
                    .args
                    .iter()
                    .nth(if method == "fallback" { 0 } else { 1 })
                else {
                    unsupported(graph);
                    return;
                };
                let loc = location(&function.file, call.span());
                let handler = match handler {
                    Expr::Lit(ExprLit {
                        lit: Lit::Str(target),
                        ..
                    }) if ["redirect", "permanent_redirect", "inertia", "view"]
                        .contains(&method.as_str()) =>
                    {
                        Some(format!("builtin::{method}::{}", target.value()))
                    }
                    Expr::Path(path) => self
                        .resolve(&function.module, &path_string(&path.path))
                        .map(|name| name.replacen("crate::", &format!("{}::", self.crate_name), 1)),
                    Expr::Closure(_) => Some(format!(
                        "{}::{{{{closure}}}}:{}:{}:{}",
                        self.crate_name, function.file, loc.line, loc.column
                    )),
                    _ => None,
                };
                let Some(handler) = handler else {
                    unsupported(graph);
                    return;
                };
                let methods = if ["get", "inertia", "view"].contains(&method.as_str())
                    || (method == "fallback" && matches!(self.laravel_minor, Some(3 | 4)))
                {
                    vec!["GET".into(), "HEAD".into()]
                } else {
                    if ["any", "fallback", "redirect", "permanent_redirect"]
                        .contains(&method.as_str())
                    {
                        vec!["ANY".into()]
                    } else {
                        vec![method.to_uppercase()]
                    }
                };
                let route = RegisteredRoute {
                    methods,
                    uri: joined(&next.prefix, &uri),
                    domain: next.domain,
                    handler,
                    excluded_middleware: next.excluded_middleware.clone(),
                    middleware: next
                        .middleware
                        .into_iter()
                        .filter(|m| !next.excluded_middleware.contains(m))
                        .collect(),
                };
                let id = format!(
                    "route:{}",
                    serde_json::to_string(&(&route.domain, &route.methods, &route.uri))
                        .expect("route identity")
                );
                if graph.nodes.iter().any(|node| node.id == id) {
                    graph.notice("duplicate_source_route", &id, "Multiple declarations share this route identity; only the first declaration is shown.", Some(loc));
                    return;
                }
                let handler_id = format!("handler:{}", route.handler);
                if !graph.nodes.iter().any(|node| node.id == handler_id) {
                    self.add_handler(&route.handler, &handler_id, graph);
                }
                graph.edges.push(Edge {
                    id: format!("registration:{id}"),
                    from: id.clone(),
                    to: handler_id,
                    kind: "route_handler".into(),
                    field: None,
                    keys: BTreeMap::new(),
                    cardinality: None,
                    evidence: vec![Evidence {
                        kind: "source_declaration".into(),
                        rule: "rust/router-declaration/v1".into(),
                        location: Some(loc.clone()),
                        pointer: None,
                    }],
                });
                graph.nodes.push(Node {
                    id,
                    kind: "route".into(),
                    label: format!("{} {}", route.methods.join("|"), route.uri),
                    symbol: None,
                    location: Some(loc),
                    fields: vec![],
                    table: None,
                    route: Some(route),
                });
            }
            Expr::Call(call)
                if !has_cfg(&call.attrs)
                    && call.args.iter().any(
                        |arg| matches!(arg, Expr::Path(path) if path.path.is_ident(router)),
                    ) =>
            {
                if let Expr::Path(path) = call.func.as_ref() {
                    if let Some(name) = self
                        .resolve(&function.module, &path_string(&path.path))
                        .filter(|name| {
                            self.functions
                                .get(name)
                                .is_some_and(|f| router_name(self, f).is_some())
                        })
                    {
                        self.route_function(&name, context, graph, stack, visited);
                    } else {
                        unsupported(graph);
                    }
                } else {
                    unsupported(graph);
                }
            }
            _ => unsupported(graph),
        }
    }
}
