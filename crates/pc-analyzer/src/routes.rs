//! Turns the registered layers into endpoints with full paths and middleware.

use crate::examples::{ALL_STEPS, Examples};
use crate::interp::{
    FileId, Func, Interp, Item, Layer, MAX_PATH, ObjId, Object, Value, param_patterns,
};
use crate::params;
use crate::secrets::secret_values;
use pc_core::{Endpoint, Param, ParamLocation};
use std::collections::{BTreeSet, HashMap, HashSet};

// Limits that keep generated or hostile route tables from costing too much.
const MAX_ROUTES: usize = 2_000;
const MAX_MIDDLEWARES: usize = 64;
/// Middleware and mounts remembered within one router.
const MAX_LOCAL: usize = 256;
/// Layer paths and remembered middleware looked at while flattening.
const MAX_WALK: usize = 5_000_000;
/// Syntax nodes read while looking for request inputs.
const MAX_SCANNED: usize = 5_000_000;

/// A stretch of one file, in bytes.
pub(crate) type Span = (FileId, usize, usize);

fn span(file: FileId, node: tree_sitter::Node<'_>) -> Span {
    (file, node.start_byte(), node.end_byte())
}

/// The function, or the factory that makes it: `() => { const x = y; return (q) => x }`.
fn with_factory(mut node: tree_sitter::Node<'_>) -> tree_sitter::Node<'_> {
    let mut at = node;
    while let Some(parent) = at.parent() {
        match parent.kind() {
            "arrow_function" | "function_expression" | "function_declaration" => node = parent,
            "return_statement" | "statement_block" | "parenthesized_expression" => {
                // Only what is returned belongs to the factory around it.
                if parent.kind() == "statement_block" && at.kind() != "return_statement" {
                    break;
                }
            }
            _ => break,
        }
        at = parent;
    }
    node
}

/// An endpoint plus what the planner needs to know about how it is reached.
pub(crate) struct Route {
    pub endpoint: Endpoint,
    /// Files that define the routers, mounts, middleware and handler on the way.
    pub chain_files: BTreeSet<FileId>,
    /// File that created the app serving this route.
    pub app_file: FileId,
    /// The handler and middleware as written where the route is registered.
    pub registrations: Vec<Span>,
    /// The functions that run for it, with the factories that make them.
    pub functions: Vec<Span>,
    pub handler: Option<Span>,
    /// Whether the handler is known as a function.
    pub handler_resolved: bool,
}

struct Walk<'i, 'a> {
    interp: &'i Interp<'a>,
    app_file: FileId,
    routes: Vec<Route>,
    index: HashMap<String, usize>,
    visits: u32,
    work: usize,
    /// Syntax nodes that may still be read for request inputs.
    scan: usize,
    /// Work that may still be done to find examples.
    example_steps: usize,
    /// What no example may be, read once there are any.
    secrets: Option<HashSet<String>>,
    /// Whether a router has more middleware than is remembered.
    cut: bool,
}

#[derive(Clone)]
struct Mw<'a> {
    item: Item<'a>,
    /// Path it was registered on, relative to its router.
    path: String,
}

pub(crate) fn flatten(interp: &Interp<'_>) -> Vec<Route> {
    let mut walk = Walk {
        interp,
        app_file: 0,
        routes: Vec::new(),
        index: HashMap::new(),
        visits: 0,
        work: 0,
        scan: MAX_SCANNED,
        example_steps: ALL_STEPS,
        secrets: None,
        cut: false,
    };
    for (id, object) in interp.objects.iter().enumerate() {
        if let Object::Router(r) = object
            && r.is_app
            && !r.mounted
        {
            walk.app_file = r.file;
            walk.router(id, "/", &[], &BTreeSet::new(), &mut Vec::new());
        }
    }
    walk.routes
}

/// Joins a mount prefix and a route path the way Express matches them.
pub(crate) fn join_path(prefix: &str, path: &str) -> String {
    let parts: Vec<&str> = prefix
        .split('/')
        .chain(path.split('/'))
        .filter(|p| !p.is_empty())
        .collect();
    format!("/{}", parts.join("/"))
}

/// Does middleware mounted at `mount` see requests for `path`?
fn covers(mount: &str, path: &str) -> bool {
    let mut segments = path.split('/').filter(|p| !p.is_empty());
    mount.split('/').filter(|p| !p.is_empty()).all(|m| {
        if m.starts_with('*') || m.starts_with('{') {
            return true;
        }
        segments
            .next()
            .is_some_and(|s| m.starts_with(':') || s.starts_with(':') || m == s)
    })
}

fn path_params(path: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut chars = path.chars().peekable();
    while let Some(c) = chars.next() {
        if c == ':' || c == '*' {
            let mut name = String::new();
            while let Some(n) = chars.peek().filter(|n| n.is_alphanumeric() || **n == '_') {
                name.push(*n);
                chars.next();
            }
            if !name.is_empty() {
                names.push(name);
            }
        }
    }
    names
}

/// Express treats a function with four parameters as an error handler.
fn is_error_handler(item: &Item<'_>) -> bool {
    matches!(&item.value, Value::Func(f) if param_patterns(f.node).len() == 4)
}

impl<'a> Walk<'_, 'a> {
    fn router(
        &mut self,
        id: ObjId,
        prefix: &str,
        inherited: &[Item<'a>],
        chain: &BTreeSet<FileId>,
        visiting: &mut Vec<ObjId>,
    ) {
        let interp = self.interp;
        let Object::Router(router) = &interp.objects[id] else {
            return;
        };
        // Routers mounted into each other many times over would multiply without end.
        self.visits += 1;
        if visiting.contains(&id) || visiting.len() > 16 || self.visits > 10_000 {
            return;
        }
        visiting.push(id);
        let mut chain = chain.clone();
        chain.insert(router.file);
        let mut local: Vec<Mw<'a>> = Vec::new();
        let mut local_files: Vec<(String, FileId)> = Vec::new();

        if prefix.len() > MAX_PATH {
            visiting.pop();
            return;
        }
        for layer in &router.layers {
            match layer {
                Layer::Use { paths, items, file } => {
                    for path in paths {
                        self.work += 1 + local.len() + local_files.len();
                        if self.work > MAX_WALK {
                            break;
                        }
                        let mut here: Vec<Item<'a>> = Vec::new();
                        for item in items {
                            let child = match item.value {
                                Value::Obj(c) if matches!(interp.objects[c], Object::Router(_)) => {
                                    Some(c)
                                }
                                _ => None,
                            };
                            if let Some(child) = child {
                                let mut passed = inherited.to_vec();
                                passed.extend(
                                    local
                                        .iter()
                                        .filter(|m| covers(&m.path, path))
                                        .map(|m| m.item.clone()),
                                );
                                passed.extend(here.iter().cloned());
                                passed.truncate(MAX_MIDDLEWARES);
                                let mut chain = chain.clone();
                                chain.insert(*file);
                                chain.extend(
                                    local_files
                                        .iter()
                                        .filter(|(p, _)| covers(p, path))
                                        .map(|(_, f)| *f),
                                );
                                self.router(
                                    child,
                                    &join_path(prefix, path),
                                    &passed,
                                    &chain,
                                    visiting,
                                );
                            } else if !is_error_handler(item) {
                                here.push(item.clone());
                            }
                        }
                        if local_files.len() < MAX_LOCAL {
                            local_files.push((path.clone(), *file));
                        }
                        self.cut |= local.len() + here.len() > MAX_LOCAL;
                        here.truncate(MAX_LOCAL.saturating_sub(local.len()));
                        local.extend(here.into_iter().map(|item| Mw {
                            item,
                            path: path.clone(),
                        }));
                    }
                }
                Layer::Route {
                    method,
                    paths,
                    items,
                    file,
                    line,
                } => {
                    for path in paths {
                        let Some((handler, own)) = items.split_last() else {
                            continue;
                        };
                        self.work += 1 + local.len() + local_files.len();
                        if self.work > MAX_WALK {
                            break;
                        }
                        let mut middlewares: Vec<Item<'a>> = inherited.to_vec();
                        middlewares.extend(
                            local
                                .iter()
                                .filter(|m| covers(&m.path, path))
                                .map(|m| m.item.clone()),
                        );
                        middlewares.extend(own.iter().cloned());
                        middlewares.truncate(MAX_MIDDLEWARES);
                        let mut chain = chain.clone();
                        chain.insert(*file);
                        chain.extend(
                            local_files
                                .iter()
                                .filter(|(p, _)| covers(p, path))
                                .map(|(_, f)| *f),
                        );
                        self.route(
                            method,
                            &join_path(prefix, path),
                            (*file, *line),
                            &middlewares,
                            handler,
                            chain,
                        );
                    }
                }
            }
        }
        visiting.pop();
    }

    fn route(
        &mut self,
        method: &str,
        path: &str,
        (file, line): (FileId, u32),
        middlewares: &[Item<'a>],
        handler: &Item<'a>,
        mut chain_files: BTreeSet<FileId>,
    ) {
        let endpoint_id = format!("{method} {path}");
        // Express runs the first registration that answers.
        if path.len() > MAX_PATH
            || self.index.contains_key(&endpoint_id)
            || self.routes.len() >= MAX_ROUTES
        {
            return;
        }
        let path_file = self.interp.files[file].path.clone();
        let mut read = Vec::new();
        let written = |item: &Item<'a>| item.source.map(|(file, node, _)| span(file, node));
        let registrations = std::iter::once(handler)
            .chain(middlewares)
            .filter_map(written)
            .collect();
        let mut functions = Vec::new();
        let mut form = params::Form::default();
        let mut examples = Examples::new(self.example_steps);
        let steps = examples.steps.left();
        let funcs: Vec<Func<'a>> = std::iter::once(handler)
            .chain(middlewares)
            .flat_map(Item::funcs)
            .collect();
        for func in funcs {
            chain_files.insert(func.file);
            functions.push(span(func.file, with_factory(func.node)));
            params::collect(
                self.interp,
                func,
                &mut read,
                &mut form,
                &mut examples,
                &mut self.scan,
            );
        }
        let items: Vec<&Item<'a>> = std::iter::once(handler).chain(middlewares).collect();
        params::validators(self.interp, &items, &mut examples);
        examples.closed |= self.cut || middlewares.len() >= MAX_MIDDLEWARES;
        self.example_steps -= examples.settle(self.interp, &items, self.example_steps);
        params::uploads(method, &items, form, self.interp.files, &mut read);

        let mut all: Vec<Param> = path_params(path)
            .into_iter()
            .map(|name| {
                read.iter()
                    .find(|p| p.location == ParamLocation::Path && p.name == name)
                    .cloned()
                    .unwrap_or(Param {
                        name,
                        location: ParamLocation::Path,
                        file: path_file.clone(),
                        line,
                        examples: vec![],
                        form: false,
                    })
            })
            .collect();
        all.extend(
            read.into_iter()
                .filter(|p| p.location != ParamLocation::Path),
        );
        let steps = steps - examples.steps.left();
        self.example_steps = self.example_steps.saturating_sub(steps);
        if !examples.is_empty() {
            let files = self.interp.files;
            let secrets = self.secrets.get_or_insert_with(|| secret_values(files));
            for param in &mut all {
                param.examples = examples.best(param.location, &param.name, secrets);
            }
        }

        // Where the function the handler is named after is written. Wrappers come first.
        let funcs = handler.funcs();
        let around = handler
            .source
            .map_or(0, |(file, node, _)| self.interp.wrappers_around(file, node));
        let location = funcs
            .get(around.min(funcs.len().saturating_sub(1)))
            .map(|func| {
                let written = &self.interp.files[func.file];
                (written.path.clone(), written.line(with_factory(func.node)))
            });
        let (handler_file, handler_line) = location.unzip();

        self.index.insert(endpoint_id.clone(), self.routes.len());
        self.routes.push(Route {
            endpoint: Endpoint {
                id: endpoint_id,
                method: method.to_owned(),
                path: path.to_owned(),
                file: path_file,
                line,
                handler: handler.name.as_deref().map(str::to_owned),
                handler_file,
                handler_line,
                middlewares: middlewares
                    .iter()
                    .map(|m| m.name.as_deref().unwrap_or("inline").to_owned())
                    .collect(),
                params: all,
            },
            chain_files,
            app_file: self.app_file,
            registrations,
            functions,
            handler: written(handler),
            handler_resolved: !handler.funcs().is_empty(),
        });
    }
}
