//! Runs the module-level code of a project far enough to know which apps and routers it
//! makes and what is registered on them. Nothing of the project is executed: the syntax
//! tree is read the way Python would run it.

use super::modules::{Modules, Target, parent};
use super::syntax::{children, field, string_value, unwrapped};
use pc_js::SourceFile;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;
use tree_sitter::Node;

/// Statements run for one project, however they are reached.
const MAX_STEPS: usize = 300_000;
const MAX_DEPTH: usize = 8;
pub(crate) const MAX_ITEMS: usize = 100;
/// Names one function call keeps.
const MAX_LOCALS: usize = 500;
/// Values kept for functions and expressions to be read later, all together.
const MAX_CAPTURED: usize = 500_000;
/// Blocks inside blocks. Code that people write stays far below it.
const MAX_NESTING: usize = 64;

pub(crate) type Locals<'a> = HashMap<&'a str, Val<'a>>;

/// The locals a value was made with, by their place in [`Interp::captures`]; 0 is none.
/// By number and not by reference: values that owned each other in a long chain would
/// be dropped by recursion as deep as the chain.
pub(crate) type Captured = usize;

/// A function or class as written.
#[derive(Clone, Copy)]
pub(crate) struct Def<'a> {
    pub file: usize,
    pub node: Node<'a>,
}

/// An expression kept as written, to be read when it is asked about.
#[derive(Clone)]
pub(crate) struct Written<'a> {
    pub file: usize,
    pub node: Node<'a>,
    pub locals: Captured,
}

#[derive(Clone)]
pub(crate) enum Val<'a> {
    Unknown,
    Module(usize),
    Folder(Rc<str>),
    /// Something from outside the project, by dotted name.
    External(Rc<str>),
    Func(Def<'a>, Captured),
    Class(Def<'a>),
    /// A FastAPI app or an `APIRouter`.
    Object(usize),
    Str(Rc<str>),
    List(Rc<Vec<Val<'a>>>),
    /// `Annotated[...]`, `Depends(f)`, `OAuth2PasswordBearer(...)`, `Settings()` and the like.
    Written(Written<'a>),
}

/// One `Depends(...)` in front of routes.
#[derive(Clone)]
pub(crate) struct DepRef<'a> {
    pub written: Written<'a>,
}

pub(crate) struct RouteDef<'a> {
    pub methods: Vec<String>,
    /// With the router's own prefix.
    pub path: String,
    pub handler: Option<Def<'a>>,
    pub handler_name: Option<String>,
    pub locals: Captured,
    pub file: usize,
    pub line: u32,
    pub deps: Vec<DepRef<'a>>,
    /// Arguments that may turn callers away and cannot be read.
    pub unread: Vec<&'static str>,
}

pub(crate) enum Item<'a> {
    Route(Rc<RouteDef<'a>>),
    Include {
        child: usize,
        prefix: String,
        deps: Vec<DepRef<'a>>,
        file: usize,
        /// Arguments of the include that may turn callers away and cannot be read.
        unread: Vec<&'static str>,
        /// A mounted app of its own does not get the parent's dependencies.
        mounted: bool,
    },
}

pub(crate) struct Object<'a> {
    pub is_app: bool,
    pub file: usize,
    pub prefix: String,
    pub deps: Vec<DepRef<'a>>,
    pub items: Vec<Item<'a>>,
    pub included: bool,
    /// What it was made with that may turn callers away and cannot be read.
    pub unread: Vec<&'static str>,
    /// Its own prefix is not known, so neither is the path of any route on it.
    pub lost_prefix: bool,
    /// Module-level names that hold this app: file and variable.
    pub holders: Vec<(usize, String)>,
    /// Set for an app that only a function nobody calls makes: file and function name.
    pub factory: Option<(usize, String)>,
    /// Project functions that run around or before requests.
    pub hooks: Vec<Def<'a>>,
    /// Middleware classes, by what they are.
    pub middleware: Vec<Val<'a>>,
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    NotRun,
    Running,
    Done,
}

pub(crate) struct Interp<'a> {
    pub files: &'a [SourceFile],
    pub modules: &'a Modules,
    pub globals: Vec<Locals<'a>>,
    state: Vec<State>,
    pub objects: Vec<Object<'a>>,
    /// Functions that have been run.
    pub called: HashSet<(usize, usize)>,
    pub steps: usize,
    pub depth: usize,
    nesting: usize,
    captures: Vec<Locals<'a>>,
    captured_values: usize,
    /// The calls and decorators that registered something: file and node.
    pub registered: HashSet<(usize, usize)>,
    /// What could not be read and may hide a route or a guard, to be said.
    pub gaps: BTreeSet<String>,
    /// Something was left unread that may guard any endpoint.
    pub incomplete: bool,
}

/// An item of a list, without the lists inside its own: `x = [x, x]` over and over would
/// otherwise be walked without end, and dropped by recursion.
fn shallow(value: Val<'_>) -> Val<'_> {
    match value {
        Val::List(items) if items.iter().any(|i| matches!(i, Val::List(_))) => {
            let flat = items.iter().map(|i| match i {
                Val::List(_) => Val::Unknown,
                i => i.clone(),
            });
            Val::List(Rc::new(flat.collect()))
        }
        value => value,
    }
}

/// Where code is being run.
pub(crate) struct Ctx<'a> {
    pub file: usize,
    /// `None` at the top of a module.
    pub locals: Option<Locals<'a>>,
    pub returned: Option<Val<'a>>,
}

impl<'a> Ctx<'a> {
    pub fn module(file: usize) -> Self {
        Self {
            file,
            locals: None,
            returned: None,
        }
    }
}

impl<'a> Interp<'a> {
    pub fn new(files: &'a [SourceFile], modules: &'a Modules) -> Self {
        Self {
            files,
            modules,
            globals: files.iter().map(|_| Locals::new()).collect(),
            state: vec![State::NotRun; files.len()],
            objects: Vec::new(),
            called: HashSet::new(),
            steps: 0,
            depth: 0,
            nesting: 0,
            captures: vec![Locals::new()],
            captured_values: 0,
            registered: HashSet::new(),
            gaps: BTreeSet::new(),
            incomplete: false,
        }
    }

    pub fn text(&self, file: usize, node: Node<'_>) -> &'a str {
        let files: &'a [SourceFile] = self.files;
        files[file]
            .source
            .get(node.byte_range())
            .unwrap_or_default()
    }

    /// Runs a module once, as the first import of it does.
    pub fn run_module(&mut self, file: usize) {
        if self.state[file] != State::NotRun || self.depth > 4 * MAX_DEPTH {
            return;
        }
        self.state[file] = State::Running;
        self.depth += 1;
        let files: &'a [SourceFile] = self.files;
        let mut ctx = Ctx::module(file);
        self.block(files[file].root(), &mut ctx);
        self.depth -= 1;
        self.state[file] = State::Done;
    }

    pub fn block(&mut self, node: Node<'a>, ctx: &mut Ctx<'a>) {
        if self.nesting >= MAX_NESTING {
            return;
        }
        self.nesting += 1;
        for statement in children(node) {
            if ctx.returned.is_some() || self.steps >= MAX_STEPS {
                break;
            }
            self.statement(statement, ctx);
        }
        self.nesting -= 1;
    }

    fn statement(&mut self, node: Node<'a>, ctx: &mut Ctx<'a>) {
        self.steps += 1;
        match node.kind() {
            "import_statement" => self.import(node, ctx),
            "import_from_statement" => self.import_from(node, ctx),
            "expression_statement" => {
                for part in children(node) {
                    match part.kind() {
                        "assignment" => {
                            self.assign(part, ctx);
                        }
                        _ => {
                            self.read_value(part, ctx);
                        }
                    }
                }
            }
            "function_definition" => self.define(node, ctx),
            "class_definition" => self.define(node, ctx),
            "decorated_definition" => self.decorated(node, ctx),
            "if_statement" => {
                let test = field(node, "condition").map_or("", |c| self.text(ctx.file, c));
                if test.contains("__name__") && test.contains("__main__") {
                    return;
                }
                for part in children(node) {
                    match part.kind() {
                        "block" => self.block(part, ctx),
                        "elif_clause" | "else_clause" => self.clause(part, ctx),
                        _ => {}
                    }
                }
            }
            "try_statement" => {
                for part in children(node) {
                    match part.kind() {
                        "block" => self.block(part, ctx),
                        "except_clause" | "else_clause" | "finally_clause" => {
                            self.clause(part, ctx)
                        }
                        _ => {}
                    }
                }
            }
            "with_statement" | "while_statement" => {
                if let Some(body) = field(node, "body") {
                    self.block(body, ctx);
                }
            }
            "for_statement" => self.for_each(node, ctx),
            "return_statement" if ctx.locals.is_some() => {
                let value = children(node).first().copied();
                let value = value.map_or(Val::Unknown, |v| self.read_value(v, ctx));
                // An early `return None` must not hide the app returned further on.
                if !matches!(value, Val::Unknown) {
                    ctx.returned = Some(value);
                }
            }
            _ => {}
        }
    }

    fn clause(&mut self, node: Node<'a>, ctx: &mut Ctx<'a>) {
        for part in children(node) {
            if part.kind() == "block" {
                self.block(part, ctx);
            }
        }
    }

    /// `for router in [users.router, items.router]:` runs its body for each.
    fn for_each(&mut self, node: Node<'a>, ctx: &mut Ctx<'a>) {
        let (Some(left), Some(body)) = (field(node, "left"), field(node, "body")) else {
            return;
        };
        let right = field(node, "right").map_or(Val::Unknown, |r| self.read_value(r, ctx));
        let items = match right {
            Val::List(items) => items.iter().take(MAX_ITEMS).cloned().collect(),
            _ => vec![Val::Unknown],
        };
        for item in items {
            if left.kind() == "identifier" {
                self.bind(ctx, self.text(ctx.file, left), item);
            }
            self.block(body, ctx);
        }
    }

    pub fn bind(&mut self, ctx: &mut Ctx<'a>, name: &'a str, value: Val<'a>) {
        match &mut ctx.locals {
            Some(locals) => {
                if locals.len() < MAX_LOCALS || locals.contains_key(name) {
                    locals.insert(name, value);
                }
            }
            None => {
                self.globals[ctx.file].insert(name, value);
            }
        }
    }

    pub fn lookup(&self, ctx: &Ctx<'a>, name: &str) -> Option<Val<'a>> {
        let local = ctx.locals.as_ref().and_then(|l| l.get(name));
        local.or_else(|| self.globals[ctx.file].get(name)).cloned()
    }

    /// `a = b = value`: every name gets it. In a loop, however long the chain is.
    fn assign(&mut self, node: Node<'a>, ctx: &mut Ctx<'a>) {
        let mut targets = Vec::new();
        let mut node = node;
        let right = loop {
            // `name: str` alone declares, but gives nothing.
            let Some(right) = field(node, "right") else {
                return;
            };
            targets.extend(field(node, "left"));
            if right.kind() != "assignment" {
                break right;
            }
            node = right;
        };
        let value = match self.read_value(right, ctx) {
            Val::Unknown => Val::Written(self.written(right, ctx)),
            value => value,
        };
        for left in targets.into_iter().rev().take(MAX_ITEMS) {
            if left.kind() != "identifier" {
                continue;
            }
            let name = self.text(ctx.file, left);
            if ctx.locals.is_none()
                && let Val::Object(id) = value
                && self.objects[id].is_app
            {
                self.objects[id].holders.push((ctx.file, name.to_owned()));
            }
            self.bind(ctx, name, value.clone());
        }
    }

    pub fn written(&mut self, node: Node<'a>, ctx: &Ctx<'a>) -> Written<'a> {
        Written {
            file: ctx.file,
            node,
            locals: self.capture(ctx),
        }
    }

    /// Keeps the locals of where code is being run. A module's names are kept anyway.
    pub fn capture(&mut self, ctx: &Ctx<'a>) -> Captured {
        match &ctx.locals {
            Some(locals)
                if !locals.is_empty() && self.captured_values + locals.len() <= MAX_CAPTURED =>
            {
                self.captured_values += locals.len();
                self.captures.push(locals.clone());
                self.captures.len() - 1
            }
            _ => 0,
        }
    }

    pub fn locals_of(&self, captured: Captured) -> Option<Locals<'a>> {
        (captured != 0).then(|| self.captures[captured].clone())
    }

    fn define(&mut self, node: Node<'a>, ctx: &mut Ctx<'a>) {
        let Some(name) = field(node, "name") else {
            return;
        };
        let def = Def {
            file: ctx.file,
            node,
        };
        let value = match node.kind() {
            "class_definition" => Val::Class(def),
            _ => Val::Func(def, self.capture(ctx)),
        };
        self.bind(ctx, self.text(ctx.file, name), value);
    }

    fn import(&mut self, node: Node<'a>, ctx: &mut Ctx<'a>) {
        for name in children(node) {
            match name.kind() {
                "dotted_name" => {
                    let dotted = self.text(ctx.file, name);
                    let target = self.load(ctx.file, dotted);
                    let first = dotted.split('.').next().unwrap_or_default();
                    let value = if first == dotted {
                        target
                    } else {
                        self.load(ctx.file, first)
                    };
                    self.bind(ctx, first, value);
                }
                "aliased_import" => {
                    let (Some(of), Some(alias)) = (field(name, "name"), field(name, "alias"))
                    else {
                        continue;
                    };
                    let value = self.load(ctx.file, self.text(ctx.file, of));
                    self.bind(ctx, self.text(ctx.file, alias), value);
                }
                _ => {}
            }
        }
    }

    /// The value of `import dotted`, with the module run.
    fn load(&mut self, from: usize, dotted: &str) -> Val<'a> {
        let modules = self.modules;
        let (target, _) = modules.absolute(&modules.paths[from], dotted);
        self.value_of(target)
    }

    fn value_of(&mut self, target: Target) -> Val<'a> {
        match target {
            Target::File(id) => {
                self.run_module(id);
                Val::Module(id)
            }
            Target::Folder(path) => Val::Folder(path.into()),
            Target::External(dotted) => Val::External(dotted.into()),
            Target::Missing(_) => Val::Unknown,
        }
    }

    fn import_from(&mut self, node: Node<'a>, ctx: &mut Ctx<'a>) {
        let Some(module) = field(node, "module_name") else {
            return;
        };
        let text = self.text(ctx.file, module);
        let base = if module.kind() == "relative_import" {
            let level = text.len() - text.trim_start_matches('.').len();
            let dotted = text.trim_start_matches('.').trim();
            let modules = self.modules;
            let target = modules.relative(&modules.paths[ctx.file], level, dotted);
            self.value_of(target)
        } else {
            self.load(ctx.file, text)
        };
        for part in children(node) {
            if part == module {
                continue;
            }
            match part.kind() {
                "wildcard_import" => {
                    if let Val::Module(id) = base {
                        let all: Vec<_> = self.globals[id]
                            .iter()
                            .filter(|(name, _)| !name.starts_with('_'))
                            .take(MAX_LOCALS * 4)
                            .map(|(name, value)| (*name, value.clone()))
                            .collect();
                        for (name, value) in all {
                            self.bind(ctx, name, value);
                        }
                    }
                }
                "dotted_name" => {
                    let name = self.text(ctx.file, part);
                    let value = self.member(&base, name);
                    self.bind(ctx, name, value);
                }
                "aliased_import" => {
                    let (Some(of), Some(alias)) = (field(part, "name"), field(part, "alias"))
                    else {
                        continue;
                    };
                    let value = self.member(&base, self.text(ctx.file, of));
                    self.bind(ctx, self.text(ctx.file, alias), value);
                }
                _ => {}
            }
        }
    }

    /// `base.name`, for modules, folders and what comes from outside.
    pub fn member(&mut self, base: &Val<'a>, name: &str) -> Val<'a> {
        let modules = self.modules;
        match base {
            Val::Module(id) => {
                self.run_module(*id);
                if let Some(value) = self.globals[*id].get(name) {
                    return value.clone();
                }
                let path = &modules.paths[*id];
                if path.ends_with("__init__.py") {
                    let target = modules.member(parent(path), name);
                    return target.map_or(Val::Unknown, |t| self.value_of(t));
                }
                Val::Unknown
            }
            Val::Folder(path) => {
                let target = modules.member(path, name);
                target.map_or(Val::Unknown, |t| self.value_of(t))
            }
            Val::External(dotted) => Val::External(format!("{dotted}.{name}").into()),
            _ => Val::Unknown,
        }
    }

    /// The value of an expression, as far as it matters here.
    pub fn read_value(&mut self, node: Node<'a>, ctx: &mut Ctx<'a>) -> Val<'a> {
        if self.depth > 4 * MAX_DEPTH || self.steps >= MAX_STEPS {
            return Val::Unknown;
        }
        self.steps += 1;
        self.depth += 1;
        let value = self.read_inner(node, ctx);
        self.depth -= 1;
        value
    }

    fn read_inner(&mut self, node: Node<'a>, ctx: &mut Ctx<'a>) -> Val<'a> {
        let node = unwrapped(node);
        match node.kind() {
            "identifier" => self
                .lookup(ctx, self.text(ctx.file, node))
                .unwrap_or(Val::Unknown),
            "attribute" => {
                let (Some(object), Some(attribute)) =
                    (field(node, "object"), field(node, "attribute"))
                else {
                    return Val::Unknown;
                };
                let base = self.read_value(object, ctx);
                self.attribute(&base, self.text(ctx.file, attribute))
            }
            "string" | "concatenated_string" => self.string(node, ctx),
            "list" | "tuple" | "set" => {
                let items = children(node).into_iter().take(MAX_ITEMS);
                let items = items.map(|c| shallow(self.read_value(c, ctx)));
                Val::List(Rc::new(items.collect()))
            }
            "binary_operator" => {
                let (Some(left), Some(right)) = (field(node, "left"), field(node, "right")) else {
                    return Val::Unknown;
                };
                match (self.read_value(left, ctx), self.read_value(right, ctx)) {
                    (Val::Str(a), Val::Str(b)) if a.len() + b.len() < 500 => {
                        Val::Str(format!("{a}{b}").into())
                    }
                    (Val::List(a), Val::List(b)) => Val::List(Rc::new(
                        a.iter().chain(b.iter()).take(MAX_ITEMS).cloned().collect(),
                    )),
                    _ => Val::Unknown,
                }
            }
            "boolean_operator" => {
                let left = field(node, "left").map_or(Val::Unknown, |n| self.read_value(n, ctx));
                match left {
                    Val::Unknown => {
                        field(node, "right").map_or(Val::Unknown, |n| self.read_value(n, ctx))
                    }
                    left => left,
                }
            }
            "conditional_expression" => {
                let first = children(node).first().copied();
                first.map_or(Val::Unknown, |n| self.read_value(n, ctx))
            }
            "call" => self.call(node, ctx),
            _ => Val::Unknown,
        }
    }

    pub fn attribute(&mut self, base: &Val<'a>, name: &str) -> Val<'a> {
        match base {
            // `app.router.include_router(...)` registers on the app.
            Val::Object(id) if name == "router" => Val::Object(*id),
            Val::Class(class) => self.class_value(*class, name, 0),
            // `settings.API_V1_STR`: what the class of the instance gives it.
            Val::Written(w) if w.node.kind() == "call" => {
                let Some(function) = field(w.node, "function") else {
                    return Val::Unknown;
                };
                let mut ctx = self.context_of(w);
                match self.read_value(function, &mut ctx) {
                    Val::Class(class) => self.class_value(class, name, 0),
                    _ => Val::Unknown,
                }
            }
            base => self.member(base, name),
        }
    }

    /// A context to read something kept as written.
    pub fn context_of(&self, written: &Written<'a>) -> Ctx<'a> {
        Ctx {
            file: written.file,
            locals: self.locals_of(written.locals),
            returned: None,
        }
    }

    /// What a class body gives `name`, itself or one of its bases.
    fn class_value(&mut self, class: Def<'a>, name: &str, depth: usize) -> Val<'a> {
        let Some(body) = field(class.node, "body") else {
            return Val::Unknown;
        };
        for statement in children(body) {
            let Some(assignment) = children(statement)
                .first()
                .filter(|c| c.kind() == "assignment")
                .copied()
            else {
                continue;
            };
            let left = field(assignment, "left");
            if left.is_some_and(|l| self.text(class.file, l) == name)
                && let Some(right) = field(assignment, "right")
            {
                let mut ctx = Ctx::module(class.file);
                return self.read_value(right, &mut ctx);
            }
        }
        if depth < 4
            && let Some(bases) = field(class.node, "superclasses")
        {
            for base in children(bases) {
                let mut ctx = Ctx::module(class.file);
                if let Val::Class(base) = self.read_value(base, &mut ctx) {
                    let value = self.class_value(base, name, depth + 1);
                    if !matches!(value, Val::Unknown) {
                        return value;
                    }
                }
            }
        }
        Val::Unknown
    }

    /// A string literal, f-strings with known parts included.
    fn string(&mut self, node: Node<'a>, ctx: &mut Ctx<'a>) -> Val<'a> {
        if let Some(text) = string_value(&self.files[ctx.file], node) {
            return Val::Str(text.into());
        }
        if node.kind() != "string" {
            return Val::Unknown;
        }
        let mut text = String::new();
        for part in children(node) {
            match part.kind() {
                "string_start" | "string_end" => {}
                "string_content" => text.push_str(self.text(ctx.file, part)),
                "interpolation" => {
                    let inside = field(part, "expression");
                    match inside.map(|e| self.read_value(e, ctx)) {
                        Some(Val::Str(value)) => text.push_str(&value),
                        _ => return Val::Unknown,
                    }
                }
                _ => return Val::Unknown,
            }
        }
        if text.len() < 500 {
            Val::Str(text.into())
        } else {
            Val::Unknown
        }
    }

    /// `file:line`, for what is said to the user.
    pub fn place(&self, file: usize, node: Node<'_>) -> String {
        let line = node.start_position().row + 1;
        format!("{}:{line}", self.modules.paths[file])
    }

    /// Whether the project was too large to be run through to its end.
    pub fn cut_short(&self) -> bool {
        self.steps >= MAX_STEPS
    }

    pub fn too_deep(&self) -> bool {
        self.depth > 4 * MAX_DEPTH || self.steps >= MAX_STEPS
    }
}
