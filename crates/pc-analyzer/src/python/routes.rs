//! Turns what was registered on the apps into endpoints with full paths, dependencies and
//! inputs.

use super::interp::{DepRef, Interp, Item, Object, RouteDef, Val};
use super::params::Read;
use super::values::{Spoken, secret_values, told};
use pc_core::{Endpoint, Param, ParamLocation};
use std::collections::{BTreeSet, HashSet};
use std::rc::Rc;

const MAX_ROUTES: usize = 2_000;
const MAX_MIDDLEWARES: usize = 64;
const MAX_WALK: usize = 100_000;
/// Middleware classes that refuse nobody for who they are.
const HARMLESS: [&str; 7] = [
    "CORSMiddleware",
    "GZipMiddleware",
    "TrustedHostMiddleware",
    "HTTPSRedirectMiddleware",
    "SessionMiddleware",
    "ProxyHeadersMiddleware",
    "CorrelationIdMiddleware",
];

/// A stretch of one file, in bytes: a function that runs for a route.
pub(crate) type Span = (usize, usize, usize);

/// An endpoint and what the planner needs to know about how it is reached.
pub(crate) struct Route {
    pub endpoint: Endpoint,
    /// Files that define the routers, mounts, handler and dependencies on the way.
    pub chain_files: BTreeSet<usize>,
    /// Which app serves it, by its place in the list of apps.
    pub app: usize,
    pub functions: Vec<Span>,
    /// Whether it takes a form or files, which needs `python-multipart`.
    pub form: bool,
    /// Whether it checks an email address, which needs `email-validator`.
    pub email: bool,
}

/// An app that nothing else mounts: what can be served.
pub(crate) struct App {
    pub file: usize,
    /// Module-level names that hold it.
    pub holders: Vec<(usize, String)>,
    pub factory: Option<(usize, String)>,
    /// Functions that run around requests or when it starts.
    pub hooks: Vec<Span>,
}

struct Walk<'i, 'a> {
    interp: &'i mut Interp<'a>,
    secrets: HashSet<String>,
    routes: Vec<Route>,
    ids: HashSet<String>,
    steps: usize,
    /// The app being walked: its middleware runs for every route below it.
    root: usize,
}

/// `/orders/{id}` is `/orders/:id`, `{rest:path}` is `*rest`; other converters are dropped.
pub(crate) fn express_path(path: &str) -> (String, Vec<String>) {
    let mut out = String::new();
    let mut names = Vec::new();
    let mut rest = path;
    while let Some(start) = rest.find('{') {
        let Some(length) = rest[start..].find('}') else {
            break;
        };
        out.push_str(&rest[..start]);
        let inside = &rest[start + 1..start + length];
        let (name, converter) = inside.split_once(':').unwrap_or((inside, ""));
        out.push(if converter == "path" { '*' } else { ':' });
        out.push_str(name);
        names.push(name.to_owned());
        rest = &rest[start + length + 1..];
    }
    out.push_str(rest);
    (out, names)
}

pub(crate) fn flatten(interp: &mut Interp<'_>) -> (Vec<Route>, Vec<App>) {
    let mut roots: Vec<usize> = (0..interp.objects.len())
        .filter(|id| interp.objects[*id].is_app && !interp.objects[*id].included)
        .collect();
    // Where two apps have the same route, the one of the usual main file wins.
    roots.sort_by_key(|id| (rank_of(interp, &interp.objects[*id]), *id));
    let secrets = secret_values(interp.files);
    let mut walk = Walk {
        interp,
        secrets,
        routes: Vec::new(),
        ids: HashSet::new(),
        steps: 0,
        root: 0,
    };
    let mut apps = Vec::new();
    for id in roots {
        let object = &walk.interp.objects[id];
        let hooks = object
            .hooks
            .iter()
            .map(|d| (d.file, d.node.start_byte(), d.node.end_byte()))
            .collect();
        apps.push(App {
            file: object.file,
            holders: object.holders.clone(),
            factory: object.factory.clone(),
            hooks,
        });
        walk.root = id;
        walk.object(
            id,
            apps.len() - 1,
            "",
            &[],
            &BTreeSet::new(),
            &mut Vec::new(),
        );
    }
    (walk.routes, apps)
}

/// 0 for an app in a file that is usually the one that is run.
fn rank_of(interp: &Interp<'_>, object: &Object<'_>) -> u32 {
    let file = object.holders.first().map_or(object.file, |(f, _)| *f);
    let path = &interp.modules.paths[file];
    let name = path.rsplit('/').next().unwrap_or(path);
    let usual = matches!(name, "main.py" | "app.py" | "asgi.py" | "server.py");
    let depth = path.matches('/').count() as u32;
    u32::from(!usual) * 100 + depth + u32::from(object.holders.is_empty()) * 1000
}

impl<'a> Walk<'_, 'a> {
    fn object(
        &mut self,
        id: usize,
        app: usize,
        prefix: &str,
        inherited: &[DepRef<'a>],
        chain: &BTreeSet<usize>,
        visiting: &mut Vec<usize>,
    ) {
        self.steps += 1;
        if visiting.contains(&id) || visiting.len() > 16 || self.steps > MAX_WALK {
            return;
        }
        visiting.push(id);
        let object = &self.interp.objects[id];
        let mut chain = chain.clone();
        chain.insert(object.file);
        let is_app = object.is_app;
        let own_deps = object.deps.clone();
        // Taken out while walking, and put back: walking needs the interpreter.
        let items = std::mem::take(&mut self.interp.objects[id].items);
        for item in &items {
            match item {
                Item::Route(route) => {
                    let mut deps = inherited.to_vec();
                    if is_app {
                        deps.extend(own_deps.iter().cloned());
                    }
                    deps.extend(route.deps.iter().cloned());
                    deps.truncate(MAX_MIDDLEWARES);
                    self.route(app, id, prefix, &route.clone(), &deps, &chain);
                }
                Item::Include {
                    child,
                    prefix: more,
                    deps,
                    file,
                    mounted,
                } => {
                    let mut passed = Vec::new();
                    if !mounted {
                        passed.extend(inherited.iter().cloned());
                        passed.extend(own_deps.iter().cloned());
                        passed.extend(deps.iter().cloned());
                        passed.truncate(MAX_MIDDLEWARES);
                    }
                    let mut chain = chain.clone();
                    chain.insert(*file);
                    let full = format!("{prefix}{more}");
                    self.object(*child, app, &full, &passed, &chain, visiting);
                }
            }
        }
        self.interp.objects[id].items = items;
        visiting.pop();
    }

    /// Whether middleware of the app may turn some callers away.
    fn guarded(&mut self, object: usize) -> bool {
        let object = &self.interp.objects[object];
        let classes = object.middleware.clone();
        let hooks = object.hooks.clone();
        hooks.into_iter().any(|h| self.interp.refuses(h))
            || classes.into_iter().any(|class| match class {
                Val::External(dotted) => {
                    let name = dotted.rsplit('.').next().unwrap_or_default();
                    !HARMLESS.contains(&name)
                }
                Val::Class(class) => self.interp.refuses(class),
                _ => true,
            })
    }

    #[allow(clippy::too_many_arguments)]
    fn route(
        &mut self,
        app: usize,
        object: usize,
        prefix: &str,
        route: &Rc<RouteDef<'a>>,
        deps: &[DepRef<'a>],
        chain: &BTreeSet<usize>,
    ) {
        let written = format!("{prefix}{}", route.path);
        let (path, names) = express_path(&written);
        let methods: Vec<&String> = route
            .methods
            .iter()
            .filter(|m| !self.ids.contains(&format!("{m} {path}")))
            .collect();
        if methods.is_empty() || self.routes.len() >= MAX_ROUTES {
            return;
        }
        let interp = &mut *self.interp;
        let mut read = Read::default();
        let mut chain = chain.clone();
        chain.insert(route.file);
        let mut middlewares = Vec::new();
        if let Some(handler) = route.handler {
            read.handler = Some((handler.file, handler.node.id()));
            interp.read_function(handler, &route.locals, &names, &mut read);
        }
        for dep in deps {
            middlewares.extend(interp.dependency_name(&dep.written));
            let depended = interp.depended(&dep.written);
            interp.read_dependency(depended, &names, &mut read);
        }
        middlewares.append(&mut read.asked_for);
        middlewares.truncate(MAX_MIDDLEWARES);
        let form = read.form;
        let email = read.email;
        let (inputs, mut read) = interp.finish(read);

        let functions = read.functions.clone();
        let mut spoken = functions.clone();
        // What the dependencies call may refuse too: `verify_token(token)`.
        for def in &functions {
            for called in interp.called_by(*def) {
                if interp.refuses(called) {
                    read.closed = true;
                    spoken.push(called);
                }
            }
        }
        read.closed |= functions.iter().any(|f| interp.refuses(*f));
        read.closed |= route.handler.is_none();
        for def in &spoken {
            chain.insert(def.file);
        }
        read.closed |= self.guarded(object) || self.guarded(self.root);

        let spoken = Spoken::new(self.interp.files, &spoken);
        let closed = read.closed.then_some(&spoken);
        let paths = &self.interp.modules.paths;
        let file = paths[route.file].clone();
        let mut params: Vec<Param> = Vec::new();
        for name in &names {
            let known = inputs
                .iter()
                .find(|i| i.location == ParamLocation::Path && i.name == *name);
            params.push(match known {
                Some(i) => Param {
                    name: name.clone(),
                    location: ParamLocation::Path,
                    file: paths[i.file].clone(),
                    line: i.line,
                    examples: told(name, i.examples.clone(), closed, &self.secrets),
                },
                None => Param {
                    name: name.clone(),
                    location: ParamLocation::Path,
                    file: file.clone(),
                    line: route.line,
                    examples: Vec::new(),
                },
            });
        }
        for input in inputs {
            if input.location == ParamLocation::Path {
                continue;
            }
            params.push(Param {
                examples: told(&input.name, input.examples, closed, &self.secrets),
                name: input.name,
                location: input.location,
                file: paths[input.file].clone(),
                line: input.line,
            });
        }
        let handler_file = route.handler.map(|h| paths[h.file].clone());
        let handler_line = route
            .handler
            .map(|h| h.node.start_position().row as u32 + 1);
        let spans: Vec<Span> = functions
            .iter()
            .map(|d| (d.file, d.node.start_byte(), d.node.end_byte()))
            .collect();
        for method in methods {
            let id = format!("{method} {path}");
            self.ids.insert(id.clone());
            self.routes.push(Route {
                endpoint: Endpoint {
                    id,
                    method: method.clone(),
                    path: path.clone(),
                    file: file.clone(),
                    line: route.line,
                    handler: route.handler_name.clone(),
                    handler_file: handler_file.clone(),
                    handler_line,
                    middlewares: middlewares.clone(),
                    params: params.clone(),
                },
                chain_files: chain.clone(),
                app,
                functions: spans.clone(),
                form,
                email,
            });
        }
    }
}
