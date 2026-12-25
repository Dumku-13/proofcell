//! Calls and decorators: making apps and routers, registering routes and mounting.

use super::interp::{Ctx, Def, DepRef, Interp, Item, Object, RouteDef, Val};
use super::syntax::{Args, children, field, unwrapped, walk};
use std::rc::Rc;
use tree_sitter::Node;

pub(crate) const METHODS: [&str; 8] = [
    "get", "post", "put", "patch", "delete", "head", "options", "trace",
];
const MAX_OBJECTS: usize = 1_000;
const MAX_ROUTES_PER_OBJECT: usize = 2_000;
const MAX_PATH: usize = 500;
const TOO_MANY: &str = "there are too many routes and routers: not all of them are listed";

/// Whether an outside name is FastAPI's (or Starlette's) class of this name.
pub(crate) fn is_framework(dotted: &str, name: &str) -> bool {
    let (module, last) = dotted.rsplit_once('.').unwrap_or(("", dotted));
    last == name
        && ["fastapi", "starlette"]
            .iter()
            .any(|p| module == *p || module.starts_with(&format!("{p}.")))
}

impl<'a> Interp<'a> {
    pub fn call(&mut self, node: Node<'a>, ctx: &mut Ctx<'a>) -> Val<'a> {
        let Some(function) = field(node, "function") else {
            return Val::Unknown;
        };
        let args = Args::of(&self.files[ctx.file], node);
        if function.kind() == "attribute"
            && let (Some(object), Some(method)) =
                (field(function, "object"), field(function, "attribute"))
        {
            let base = self.read_value(object, ctx);
            let method = self.text(ctx.file, method);
            if let Val::Object(id) = base {
                return self.method(id, method, node, &args, ctx);
            }
            if method == "append" || method == "extend" {
                return Val::Unknown;
            }
            let callee = self.attribute(&base, method);
            return self.invoke(callee, node, &args, ctx);
        }
        let callee = self.read_value(function, ctx);
        self.invoke(callee, node, &args, ctx)
    }

    fn invoke(
        &mut self,
        callee: Val<'a>,
        node: Node<'a>,
        args: &Args<'a>,
        ctx: &mut Ctx<'a>,
    ) -> Val<'a> {
        match callee {
            Val::External(dotted) => {
                if is_framework(&dotted, "FastAPI") || is_framework(&dotted, "Starlette") {
                    return self.create(true, args, ctx);
                }
                if is_framework(&dotted, "APIRouter") || is_framework(&dotted, "Router") {
                    return self.create(false, args, ctx);
                }
                // `os.getenv("PREFIX", "/api")`: with nothing set, the fallback holds.
                if matches!(&*dotted, "os.getenv" | "os.environ.get") {
                    let fallback = args.get(1, "default");
                    return fallback.map_or(Val::Unknown, |f| self.read_value(f, ctx));
                }
                self.arguments(args, ctx);
                Val::Written(self.written(node, ctx))
            }
            Val::Func(def, captured) => {
                let values = self.arguments(args, ctx);
                self.run_function(def, captured, &values.0, &values.1)
            }
            // An app or router of the project's own subclass.
            Val::Class(class) => match self.framework_base(class, 0) {
                Some(is_app) => self.create(is_app, args, ctx),
                None => Val::Written(self.written(node, ctx)),
            },
            _ => {
                self.arguments(args, ctx);
                Val::Unknown
            }
        }
    }

    fn framework_base(&mut self, class: Def<'a>, depth: usize) -> Option<bool> {
        let bases = field(class.node, "superclasses")?;
        for base in children(bases) {
            let mut ctx = Ctx::module(class.file);
            match self.read_value(base, &mut ctx) {
                Val::External(d) if is_framework(&d, "FastAPI") => return Some(true),
                Val::External(d) if is_framework(&d, "APIRouter") => return Some(false),
                Val::Class(base) if depth < 4 => {
                    if let found @ Some(_) = self.framework_base(base, depth + 1) {
                        return found;
                    }
                }
                _ => {}
            }
        }
        None
    }

    /// The values passed to a call, which also runs what they contain.
    #[allow(clippy::type_complexity)]
    fn arguments(
        &mut self,
        args: &Args<'a>,
        ctx: &mut Ctx<'a>,
    ) -> (Vec<Val<'a>>, Vec<(&'a str, Val<'a>)>) {
        let positional = args.positional.iter();
        let positional = positional.map(|a| self.read_value(*a, ctx)).collect();
        let named = args.named.iter();
        let named = named.map(|(n, a)| (*n, self.read_value(*a, ctx))).collect();
        (positional, named)
    }

    /// Runs a project function with these values and gives what it returns.
    pub fn run_function(
        &mut self,
        def: Def<'a>,
        captured: super::interp::Captured,
        positional: &[Val<'a>],
        named: &[(&'a str, Val<'a>)],
    ) -> Val<'a> {
        if self.too_deep() || self.depth > 2 * 8 {
            return Val::Unknown;
        }
        let key = (def.file, def.node.id());
        // Each function is followed into a few times at most.
        if !self.called.insert(key) && self.depth > 8 {
            return Val::Unknown;
        }
        let Some(body) = field(def.node, "body") else {
            return Val::Unknown;
        };
        let mut locals = self.locals_of(captured).unwrap_or_default();
        if let Some(parameters) = field(def.node, "parameters") {
            let mut position = 0;
            for parameter in children(parameters) {
                let Some(name) = parameter_name(parameter) else {
                    continue;
                };
                let name = self.text(def.file, name);
                if matches!(name, "self" | "cls") {
                    continue;
                }
                let given = named.iter().find(|(n, _)| *n == name).map(|(_, v)| v);
                let given = given.or_else(|| positional.get(position)).cloned();
                position += 1;
                let value = match (given, field(parameter, "value")) {
                    (Some(value), _) => value,
                    (None, Some(default)) => {
                        let mut ctx = Ctx::module(def.file);
                        self.read_value(default, &mut ctx)
                    }
                    (None, None) => Val::Unknown,
                };
                locals.insert(name, value);
            }
        }
        let mut ctx = Ctx {
            file: def.file,
            locals: Some(locals),
            returned: None,
        };
        self.depth += 1;
        self.block(body, &mut ctx);
        self.depth -= 1;
        ctx.returned.unwrap_or(Val::Unknown)
    }

    fn create(&mut self, is_app: bool, args: &Args<'a>, ctx: &mut Ctx<'a>) -> Val<'a> {
        if self.objects.len() >= MAX_OBJECTS {
            return Val::Unknown;
        }
        let (deps, readable) = self.dependencies(args, ctx);
        let mut unread = Vec::new();
        if !readable {
            unread.push("dependencies");
        }
        let prefix = match args
            .named("prefix")
            .filter(|p| !is_app && p.kind() != "none")
        {
            Some(written) => match self.read_value(written, ctx) {
                Val::Str(p) => Some(p.to_string()),
                _ => None,
            },
            None => Some(String::new()),
        };
        // `FastAPI(**options)` may hold dependencies or middleware.
        if args.splat {
            unread.push("**arguments");
        }
        // A route class of its own may check every request.
        if args.named("route_class").is_some() {
            unread.push("route_class");
        }
        let mut middleware = Vec::new();
        if let Some(written) = args.named("middleware").filter(|m| m.kind() != "none") {
            match self.read_value(written, ctx) {
                Val::List(items) => {
                    middleware.extend(items.iter().map(|item| self.middleware_class(item)));
                }
                _ => unread.push("middleware"),
            }
        }
        let mut hooks = Vec::new();
        for name in ["lifespan", "on_startup", "on_shutdown"] {
            if let Some(value) = args.named(name).map(|v| self.read_value(v, ctx)) {
                collect_functions(&value, &mut hooks);
            }
        }
        if let Some(table) = args.named("exception_handlers") {
            let mut found = Vec::new();
            walk(table, &mut |n| {
                if n.kind() == "identifier" {
                    found.push(n);
                }
                true
            });
            for name in found {
                if let Val::Func(def, _) = self.read_value(name, ctx) {
                    hooks.push(def);
                }
            }
        }
        self.objects.push(Object {
            is_app,
            file: ctx.file,
            lost_prefix: prefix.is_none(),
            prefix: prefix.unwrap_or_default(),
            unread,
            deps,
            items: Vec::new(),
            included: false,
            holders: Vec::new(),
            factory: None,
            hooks,
            middleware,
        });
        Val::Object(self.objects.len() - 1)
    }

    /// `Middleware(Class, ...)`: the class, or unknown.
    fn middleware_class(&mut self, item: &Val<'a>) -> Val<'a> {
        let Val::Written(written) = item else {
            return Val::Unknown;
        };
        let args = Args::of(&self.files[written.file], written.node);
        match args.get(0, "cls") {
            Some(class) => {
                let mut ctx = self.context_of(written);
                self.read_value(class, &mut ctx)
            }
            None => Val::Unknown,
        }
    }

    /// `dependencies=[Depends(a), ...]`, and whether all of it could be read.
    fn dependencies(&mut self, args: &Args<'a>, ctx: &mut Ctx<'a>) -> (Vec<DepRef<'a>>, bool) {
        let Some(list) = args.named("dependencies").filter(|l| l.kind() != "none") else {
            return (Vec::new(), true);
        };
        let Val::List(items) = self.read_value(list, ctx) else {
            return (Vec::new(), false);
        };
        let found: Vec<_> = items
            .iter()
            .filter_map(|item| match item {
                Val::Written(written) => Some(DepRef {
                    written: written.clone(),
                }),
                _ => None,
            })
            .collect();
        // A list as long as the limit may have been cut.
        let readable = found.len() == items.len() && items.len() < super::interp::MAX_ITEMS;
        (found, readable)
    }

    fn method(
        &mut self,
        id: usize,
        method: &str,
        node: Node<'a>,
        args: &Args<'a>,
        ctx: &mut Ctx<'a>,
    ) -> Val<'a> {
        let line = node.start_position().row as u32 + 1;
        let here = (ctx.file, node.id());
        match method {
            "include_router" => {
                let child = args.get(0, "router").map(|r| self.read_value(r, ctx));
                if let Some(Val::Object(child)) = child {
                    self.registered.insert(here);
                    let prefix = match args.named("prefix").filter(|p| p.kind() != "none") {
                        Some(written) => match self.read_value(written, ctx) {
                            Val::Str(p) => Some(p.to_string()),
                            _ => None,
                        },
                        None => Some(String::new()),
                    };
                    let (deps, readable) = self.dependencies(args, ctx);
                    let mut unread = Vec::new();
                    if !readable {
                        unread.push("dependencies");
                    }
                    if args.splat {
                        unread.push("**arguments");
                    }
                    match prefix {
                        Some(prefix) => {
                            self.include(id, child, prefix, deps, unread, ctx.file, false)
                        }
                        None => self.lose(child, ctx.file, node),
                    }
                }
            }
            "mount" => {
                let path = args.get(0, "path").map(|p| self.read_value(p, ctx));
                let app = args.get(1, "app").map(|a| self.read_value(a, ctx));
                if let Some(Val::Object(child)) = app {
                    self.registered.insert(here);
                    match path {
                        Some(Val::Str(path)) => {
                            let path = path.trim_end_matches('/').to_owned();
                            self.include(id, child, path, Vec::new(), Vec::new(), ctx.file, true);
                        }
                        _ => self.lose(child, ctx.file, node),
                    }
                }
            }
            "add_api_route" | "add_route" => {
                let path = args.get(0, "path").map(|p| self.read_value(p, ctx));
                let endpoint = args.get(1, "endpoint").or_else(|| args.named("route"));
                let endpoint = endpoint.map(|e| (e, self.read_value(e, ctx)));
                if let Some(Val::Str(path)) = path {
                    self.registered.insert(here);
                    let methods = self.methods(args, ctx);
                    let (handler, name) = match endpoint {
                        Some((written, value)) => {
                            let name = super::syntax::last_name(&self.files[ctx.file], written);
                            let def = match value {
                                Val::Func(def, _) => Some(def),
                                _ => None,
                            };
                            (def, (!name.is_empty()).then(|| name.to_owned()))
                        }
                        None => (None, None),
                    };
                    let (deps, readable) = self.dependencies(args, ctx);
                    let unread = unread_of(args, readable);
                    self.route(id, methods, &path, handler, name, ctx, line, deps, unread);
                }
            }
            "add_middleware" => {
                self.registered.insert(here);
                let class = args.get(0, "middleware_class");
                let class = class.map_or(Val::Unknown, |c| self.read_value(c, ctx));
                self.objects[id].middleware.push(class);
            }
            "add_event_handler" | "add_exception_handler" => {
                if let Some(Val::Func(def, _)) =
                    args.positional.get(1).map(|h| self.read_value(*h, ctx))
                {
                    self.objects[id].hooks.push(def);
                }
            }
            // `app.get("/x")(handler)`: the decorator applied by hand.
            _ => {
                self.arguments(args, ctx);
            }
        }
        Val::Unknown
    }

    /// A router or app put under a path that cannot be read: its routes are not listed,
    /// and they are not listed without the prefix either.
    fn lose(&mut self, child: usize, file: usize, node: Node<'_>) {
        self.objects[child].included = true;
        let place = self.place(file, node);
        self.gaps.insert(format!(
            "{place}: the path this is put under cannot be read, so its routes are not listed"
        ));
    }

    #[allow(clippy::too_many_arguments)]
    fn include(
        &mut self,
        parent: usize,
        child: usize,
        prefix: String,
        deps: Vec<DepRef<'a>>,
        unread: Vec<&'static str>,
        file: usize,
        mounted: bool,
    ) {
        if parent == child {
            return;
        }
        if self.objects[parent].items.len() >= MAX_ROUTES_PER_OBJECT {
            self.gaps.insert(TOO_MANY.to_owned());
            return;
        }
        self.objects[child].included = true;
        self.objects[parent].items.push(Item::Include {
            child,
            prefix,
            deps,
            unread,
            file,
            mounted,
        });
    }

    fn methods(&mut self, args: &Args<'a>, ctx: &mut Ctx<'a>) -> Vec<String> {
        let listed = args.named("methods").map(|m| self.read_value(m, ctx));
        let found: Vec<String> = match listed {
            Some(Val::List(items)) => items
                .iter()
                .filter_map(|m| match m {
                    Val::Str(m) => Some(m.to_ascii_uppercase()),
                    _ => None,
                })
                .filter(|m| METHODS.contains(&m.to_ascii_lowercase().as_str()))
                .collect(),
            _ => Vec::new(),
        };
        if found.is_empty() {
            vec!["GET".to_owned()]
        } else {
            found
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn route(
        &mut self,
        id: usize,
        methods: Vec<String>,
        path: &str,
        handler: Option<Def<'a>>,
        handler_name: Option<String>,
        ctx: &Ctx<'a>,
        line: u32,
        deps: Vec<DepRef<'a>>,
        unread: Vec<&'static str>,
    ) {
        let locals = self.capture(ctx);
        let object = &self.objects[id];
        let place = format!("{}:{line}", self.modules.paths[ctx.file]);
        if object.lost_prefix {
            self.gaps.insert(format!(
                "{place}: the prefix of the router of this route cannot be read, so it is \
                 not listed"
            ));
            return;
        }
        let path = format!("{}{path}", object.prefix);
        if !path.starts_with('/') || path.len() > MAX_PATH {
            self.gaps.insert(format!(
                "{place}: this route is not listed, its path is not one a request can have"
            ));
            return;
        }
        if object.items.len() >= MAX_ROUTES_PER_OBJECT {
            self.gaps.insert(TOO_MANY.to_owned());
            return;
        }
        // A router's own dependencies are fixed to a route when it is registered.
        let mut all = if object.is_app {
            Vec::new()
        } else {
            object.deps.clone()
        };
        all.extend(deps);
        let route = RouteDef {
            methods,
            path,
            handler,
            handler_name,
            locals,
            file: ctx.file,
            line,
            deps: all,
            unread,
        };
        self.objects[id].items.push(Item::Route(Rc::new(route)));
    }

    pub fn decorated(&mut self, node: Node<'a>, ctx: &mut Ctx<'a>) {
        let Some(definition) = field(node, "definition") else {
            return;
        };
        let decorators: Vec<_> = children(node)
            .into_iter()
            .filter(|c| c.kind() == "decorator")
            .collect();
        let name = field(definition, "name").map(|n| self.text(ctx.file, n));
        let def = Def {
            file: ctx.file,
            node: definition,
        };
        let value = match definition.kind() {
            "class_definition" => Val::Class(def),
            _ => Val::Func(def, self.capture(ctx)),
        };
        for decorator in decorators {
            let Some(expression) = children(decorator).first().copied() else {
                continue;
            };
            self.decorator(unwrapped(expression), def, name, ctx);
        }
        if let Some(name) = name {
            self.bind(ctx, name, value);
        }
    }

    fn decorator(
        &mut self,
        expression: Node<'a>,
        def: Def<'a>,
        name: Option<&'a str>,
        ctx: &mut Ctx<'a>,
    ) {
        let call = (expression.kind() == "call").then_some(expression);
        let target = call.map_or(Some(expression), |c| field(c, "function"));
        let Some(target) = target.filter(|t| t.kind() == "attribute") else {
            return;
        };
        let (Some(object), Some(method)) = (field(target, "object"), field(target, "attribute"))
        else {
            return;
        };
        let Val::Object(id) = self.read_value(object, ctx) else {
            return;
        };
        let method = self.text(ctx.file, method);
        let args = call.map_or_else(Default::default, |c| Args::of(&self.files[ctx.file], c));
        let line = expression.start_position().row as u32 + 1;
        let here = (ctx.file, expression.id());
        match method {
            "middleware" | "exception_handler" | "on_event" => {
                self.registered.insert(here);
                self.objects[id].hooks.push(def);
            }
            "api_route" | "route" => {
                self.registered.insert(here);
                self.decorated_route(id, None, &args, def, name, ctx, line);
            }
            method if METHODS.contains(&method) => {
                self.registered.insert(here);
                let method = method.to_ascii_uppercase();
                self.decorated_route(id, Some(method), &args, def, name, ctx, line);
            }
            _ => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn decorated_route(
        &mut self,
        id: usize,
        method: Option<String>,
        args: &Args<'a>,
        def: Def<'a>,
        name: Option<&'a str>,
        ctx: &mut Ctx<'a>,
        line: u32,
    ) {
        let Some(Val::Str(path)) = args.get(0, "path").map(|p| self.read_value(p, ctx)) else {
            self.gaps.insert(format!(
                "{}:{line}: the path of this route cannot be read, so it is not listed",
                self.modules.paths[ctx.file]
            ));
            return;
        };
        let methods = method.map_or_else(|| self.methods(args, ctx), |m| vec![m]);
        let (deps, readable) = self.dependencies(args, ctx);
        let unread = unread_of(args, readable);
        let handler = (def.node.kind() == "function_definition").then_some(def);
        let name = name.map(str::to_owned);
        self.route(id, methods, &path, handler, name, ctx, line, deps, unread);
    }

    /// Apps that only a function makes which nothing calls, as with `uvicorn --factory`.
    pub fn run_factories(&mut self) {
        let files = self.files;
        for (file, source) in files.iter().enumerate() {
            if super::files::is_test_file(&source.path) {
                continue;
            }
            let mut names: Vec<_> = self.globals[file]
                .iter()
                .filter_map(|(name, value)| match value {
                    Val::Func(def, captured) if def.file == file => Some((*name, *def, *captured)),
                    _ => None,
                })
                .collect();
            names.sort_by_key(|(_, def, _)| def.node.start_byte());
            for (name, def, captured) in names {
                let makes = self.text(file, def.node).contains("FastAPI(");
                if !makes || self.called.contains(&(def.file, def.node.id())) {
                    continue;
                }
                if let Val::Object(id) = self.run_function(def, captured, &[], &[])
                    && self.objects[id].is_app
                    && self.objects[id].holders.is_empty()
                {
                    self.objects[id].factory = Some((file, name.to_owned()));
                }
            }
        }
    }
}

fn collect_functions<'a>(value: &Val<'a>, into: &mut Vec<Def<'a>>) {
    match value {
        Val::Func(def, _) => into.push(*def),
        Val::List(items) => items.iter().for_each(|v| collect_functions(v, into)),
        _ => {}
    }
}

/// What a route is registered with that may turn callers away and cannot be read.
fn unread_of(args: &Args<'_>, dependencies_readable: bool) -> Vec<&'static str> {
    let mut unread = Vec::new();
    if !dependencies_readable {
        unread.push("dependencies");
    }
    if args.splat {
        unread.push("**arguments");
    }
    unread
}

/// The name of one parameter of a function, whatever else is written with it.
pub(crate) fn parameter_name(parameter: Node<'_>) -> Option<Node<'_>> {
    match parameter.kind() {
        "identifier" => Some(parameter),
        "default_parameter" | "typed_default_parameter" => field(parameter, "name"),
        "typed_parameter" => {
            let first = children(parameter).first().copied()?;
            (first.kind() == "identifier").then_some(first)
        }
        _ => None,
    }
}
