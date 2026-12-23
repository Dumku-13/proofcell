//! Follows request input through the program: assignments, destructuring,
//! strings, function calls and imports, until it reaches a dangerous call or
//! something that makes it safe. Calls are evaluated in `calls`.

use super::value::{Env, Kind, Module, Taint, Val, cap_text, class, join, merge};
use pc_core::TraceStep;
use pc_js::{Import, SourceFile, string_value, walk};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;
use tree_sitter::Node;

const MAX_DEPTH: usize = 10;
/// Stops a pathological project from running for ever.
const MAX_CALLS: u32 = 20_000;
/// Guards against a stack overflow from source nested deeper than real code
/// ever is (generated or minified input, say). This is tree depth, not call
/// depth: `MAX_DEPTH` already bounds how many function calls are followed.
const MAX_SYNTAX_DEPTH: usize = 150;
/// Bounds the work one file's expressions can cost even with no function
/// calls at all, so a huge flat statement list or expression chain cannot
/// run for ever either.
const MAX_STEPS: u32 = 400_000;

/// File and line.
pub(crate) type Place = (String, u32);

/// Request input arriving at a dangerous call.
pub(crate) struct Hit {
    pub class: u16,
    pub file: String,
    pub line: u32,
    pub code: String,
    pub source: String,
    pub trace: Vec<TraceStep>,
}

/// A call that is risky whatever reaches it.
pub(crate) struct Dangerous {
    pub what: &'static str,
    pub file: String,
    pub line: u32,
    pub code: String,
}

#[derive(Clone, Default)]
struct ModuleInfo<'t> {
    env: Env<'t>,
    exports: Val<'t>,
}

/// State of the function (or module) being walked.
pub(crate) struct Frame<'t> {
    pub file: usize,
    pub returns: Val<'t>,
    pub exports: Val<'t>,
    pub depth: usize,
}

pub(crate) struct Engine<'t> {
    pub files: &'t [SourceFile],
    root: &'t Path,
    modules: HashMap<usize, Rc<ModuleInfo<'t>>>,
    loading: HashSet<usize>,
    /// Keyed by place and sink class so each is reported once.
    /// By place, class and the line the input was read on: a helper that several routes call
    /// has one hit for each.
    pub hits: BTreeMap<(String, u32, u16, Option<Place>), Hit>,
    pub dangerous: BTreeMap<(String, u32), Dangerous>,
    stack: Vec<(usize, usize)>,
    memo: HashMap<(usize, usize, String), Val<'t>>,
    /// Functions already walked as an inline callback or a call.
    visited: HashSet<(usize, usize)>,
    calls: u32,
    /// Current depth of nested `eval`/`exec`/`facts` calls, i.e. how deep the
    /// expression tree being walked right now is.
    pub(super) syntax_depth: usize,
    /// Total `eval`/`exec`/`facts` steps taken, across the whole scan.
    pub(super) steps: u32,
    /// Files where analysis had to stop early because of `MAX_SYNTAX_DEPTH`
    /// or `MAX_STEPS`, so the scan can say they were not fully covered.
    pub overflowed: HashSet<usize>,
    /// Counts every time a budget cut a walk short, including a second cut
    /// in a file already in `overflowed`. A memoized result is only as good
    /// as "this count did not move while it was computed": checking
    /// `overflowed.len()` instead would miss a second cut in the same file.
    pub(super) truncations: u64,
    /// Files that import a SQL-only query builder (knex). `find`/`findOne`/
    /// etc. there is that builder's own API, not a NoSQL query object --
    /// computed once up front, not per call site, so checking it never
    /// repeats the per-call-site cost a large file would otherwise pay
    /// again and again.
    pub(super) sql_orm_files: HashSet<usize>,
    /// Files that import Prisma, which can itself target MongoDB: the
    /// `where`-key heuristic `database_sinks` otherwise trusts is not
    /// trusted here.
    pub(super) prisma_files: HashSet<usize>,
}

const REQUEST_NAMES: [&str; 2] = ["req", "request"];
const RESPONSE_NAMES: [&str; 3] = ["res", "response", "reply"];

/// Properties of a request that the caller controls.
const INPUT_PROPS: [&str; 14] = [
    "query",
    "body",
    "params",
    "headers",
    "cookies",
    "signedCookies",
    "url",
    "originalUrl",
    "path",
    "hostname",
    "host",
    "rawBody",
    "files",
    "file",
];

pub(crate) fn is_function(node: Node<'_>) -> bool {
    matches!(
        node.kind(),
        "arrow_function"
            | "function_expression"
            | "function_declaration"
            | "method_definition"
            | "generator_function"
            | "generator_function_declaration"
    )
}

/// The parameter patterns of a function, without TypeScript annotations.
pub(super) fn parameters(node: Node<'_>) -> Vec<Node<'_>> {
    if let Some(single) = node.child_by_field_name("parameter") {
        return vec![single];
    }
    let Some(list) = node.child_by_field_name("parameters") else {
        return Vec::new();
    };
    list.named_children(&mut list.walk())
        .filter(|p| p.kind() != "comment")
        .map(|p| p.child_by_field_name("pattern").unwrap_or(p))
        .collect()
}

/// Whether these are the parameters of a handler: the first is called like a request, or takes
/// one apart in front of a response, as in `({ query }, res) => ...`.
fn takes_request(file: &SourceFile, parameters: &[Node<'_>]) -> bool {
    let Some(first) = parameters.first() else {
        return false;
    };
    REQUEST_NAMES.contains(&file.text(*first))
        || (first.kind() == "object_pattern"
            && parameters
                .get(1)
                .is_some_and(|p| RESPONSE_NAMES.contains(&file.text(*p))))
}

fn named<'t>(node: Node<'t>) -> Vec<Node<'t>> {
    node.named_children(&mut node.walk())
        .filter(|c| c.kind() != "comment")
        .collect()
}

pub(crate) fn first_named(node: Node<'_>) -> Option<Node<'_>> {
    named(node).into_iter().next()
}

impl<'t> Engine<'t> {
    pub fn new(files: &'t [SourceFile], root: &'t Path) -> Self {
        let sql_orm_files = files
            .iter()
            .enumerate()
            .filter(|(_, f)| super::calls::is_sql_orm_file(&f.source))
            .map(|(index, _)| index)
            .collect();
        let prisma_files = files
            .iter()
            .enumerate()
            .filter(|(_, f)| super::calls::is_prisma_file(&f.source))
            .map(|(index, _)| index)
            .collect();
        Self {
            files,
            root,
            modules: HashMap::new(),
            loading: HashSet::new(),
            hits: BTreeMap::new(),
            dangerous: BTreeMap::new(),
            stack: Vec::new(),
            memo: HashMap::new(),
            visited: HashSet::new(),
            calls: 0,
            syntax_depth: 0,
            steps: 0,
            overflowed: HashSet::new(),
            truncations: 0,
            sql_orm_files,
            prisma_files,
        }
    }

    /// Marks `file`, and every file on the call stack right now, as not
    /// fully analyzed: a truncation inside a called function makes the
    /// caller's own flow analysis incomplete too, not only the callee's.
    fn mark_overflowed(&mut self, file: usize) {
        self.truncations += 1;
        self.overflowed.insert(file);
        for (caller, _) in self.stack.clone() {
            self.overflowed.insert(caller);
        }
    }

    /// True once further walking of this file's syntax tree is pointless:
    /// the recursion is too deep or the scan has done enough work already.
    /// Call before recursing into `eval`/`exec`/`facts`, never instead of it.
    pub(super) fn over_budget(&mut self, file: usize) -> bool {
        let over = self.syntax_depth > MAX_SYNTAX_DEPTH || self.steps > MAX_STEPS;
        if over {
            self.mark_overflowed(file);
        }
        over
    }

    pub fn run(&mut self) {
        for index in 0..self.files.len() {
            self.module(index);
        }
        // Handlers that nothing called from here: exported, or wired up elsewhere.
        for index in 0..self.files.len() {
            let mut entries = Vec::new();
            walk(self.files[index].root(), &mut |n| {
                if is_function(n) && takes_request(&self.files[index], &parameters(n)) {
                    entries.push(n);
                }
            });
            for node in entries {
                // The function around it comes first, such as `async function main()`: it
                // reaches the handler with the names declared there.
                let around = std::iter::successors(node.parent(), |n| n.parent())
                    .filter(|n| is_function(*n))
                    .last();
                for function in around.into_iter().chain([node]) {
                    if !self.visited.contains(&(index, function.id())) {
                        let env = self.module(index).env.clone();
                        self.run_function(index, function, env, &[], 0);
                    }
                }
            }
        }
    }

    pub fn file(&self, index: usize) -> &'t SourceFile {
        &self.files[index]
    }

    pub fn step(&self, file: usize, node: Node<'t>, note: impl Into<String>) -> TraceStep {
        let source = self.file(file);
        let line = source.line(node);
        TraceStep {
            file: source.path.clone(),
            line,
            code: source.line_text(line).to_owned(),
            note: note.into(),
        }
    }

    fn module(&mut self, index: usize) -> Rc<ModuleInfo<'t>> {
        if let Some(info) = self.modules.get(&index) {
            return info.clone();
        }
        if !self.loading.insert(index) {
            return Rc::new(ModuleInfo::default());
        }
        let mut env = Env::new();
        let mut frame = Frame {
            file: index,
            returns: Val::default(),
            exports: Val::of(Kind::Object(Rc::new(BTreeMap::new()))),
            depth: 0,
        };
        self.exec(self.file(index).root(), &mut env, &mut frame);
        let info = Rc::new(ModuleInfo {
            env,
            exports: frame.exports,
        });
        self.modules.insert(index, info.clone());
        self.loading.remove(&index);
        info
    }

    /// The top-level bindings of a file.
    pub fn module_env(&mut self, file: usize) -> Env<'t> {
        self.module(file).env.clone()
    }

    pub fn export(&mut self, file: usize, name: &str) -> Val<'t> {
        let exports = self.module(file).exports.clone();
        match &exports.kind {
            Kind::Object(map) => map.get(name).cloned().unwrap_or_default(),
            _ if name == "default" => exports,
            _ => Val::default(),
        }
    }

    pub fn exports_of(&mut self, file: usize) -> Val<'t> {
        self.module(file).exports.clone()
    }

    /// Resolves `require(spec)` or `import ... from spec` written in `file`.
    pub fn import(&self, file: usize, spec: &str) -> Option<Module> {
        match pc_js::resolve(self.root, &self.file(file).path, spec) {
            Import::File(path) => self
                .files
                .iter()
                .position(|f| f.path == path)
                .map(Module::File),
            Import::Package(name) => Some(Module::Named(
                // Keep subpaths that change the API, such as `fs-extra/...`.
                name,
            )),
            Import::Builtin(name) => Some(Module::Named(name)),
            Import::Missing(_) => None,
        }
    }

    /// Runs a function body with the given arguments and returns what it returns.
    pub fn run_function(
        &mut self,
        file: usize,
        node: Node<'t>,
        mut env: Env<'t>,
        args: &[Val<'t>],
        depth: usize,
    ) -> Val<'t> {
        let id = (file, node.id());
        if self.stack.contains(&id) {
            // Already being evaluated higher up: a real cycle, not a loss of
            // coverage, so this file is not marked as incompletely analyzed.
            return Val::default();
        }
        if depth > MAX_DEPTH || self.calls > MAX_CALLS {
            self.mark_overflowed(file);
            return Val::default();
        }
        self.calls += 1;
        self.visited.insert(id);
        self.stack.push(id);
        let mut frame = Frame {
            file,
            returns: Val::default(),
            exports: Val::default(),
            depth,
        };
        let patterns = parameters(node);
        let handler = takes_request(self.file(file), &patterns);
        for (position, pattern) in patterns.into_iter().enumerate() {
            let name = self.file(file).text(pattern);
            let given = args.get(position).cloned().unwrap_or_default();
            let value = if given.taint.is_none() && matches!(given.kind, Kind::Other) {
                if REQUEST_NAMES.contains(&name) || (handler && position == 0) {
                    Val::of(Kind::Request)
                } else if RESPONSE_NAMES.contains(&name) {
                    Val::of(Kind::Response { safe_type: false })
                } else {
                    given
                }
            } else {
                given
            };
            self.bind(pattern, value, &mut env, &mut frame);
        }
        if let Some(body) = node.child_by_field_name("body") {
            if body.kind() == "statement_block" {
                self.exec(body, &mut env, &mut frame);
            } else {
                frame.returns = self.eval(body, &mut env, &mut frame);
            }
        }
        self.stack.pop();
        frame.returns
    }

    /// A call to a project function, remembered by what was passed in.
    pub fn call_function(
        &mut self,
        file: usize,
        node: Node<'t>,
        closure: Option<&Env<'t>>,
        args: Vec<Val<'t>>,
        depth: usize,
    ) -> Val<'t> {
        let signature: String = args
            .iter()
            .map(|a| {
                let kind = match a.kind {
                    Kind::Request => 'r',
                    Kind::Response { .. } => 's',
                    _ => 'o',
                };
                let Some(t) = &a.taint else {
                    return format!("{kind},");
                };
                // Where it was read counts: `q` of one route is not `q` of another.
                let (file, line) = t.steps.first().map_or(("", 0), |s| (&s.file, s.line));
                format!("{kind}{}:{}:{file}:{line},", t.bits, t.source)
            })
            .collect();
        let key = (file, node.id(), signature);
        if let Some(known) = self.memo.get(&key) {
            return known.clone();
        }
        let env = match closure {
            Some(env) => env.clone(),
            None => self.module(file).env.clone(),
        };
        let truncations_before = self.truncations;
        let result = self.run_function(file, node, env, &args, depth);
        // A truncated result must not be reused at another call site as if
        // it were complete. `truncations` only ever increases, so this is
        // exact even when the file truncated is already in `overflowed`
        // (checking that set's size would miss a second cut there).
        if self.truncations == truncations_before {
            self.memo.insert(key, result.clone());
        }
        result
    }

    fn hoist(&mut self, block: Node<'t>, env: &mut Env<'t>, frame: &Frame<'t>) {
        for child in named(block) {
            let child = child.child_by_field_name("declaration").unwrap_or(child);
            if matches!(
                child.kind(),
                "function_declaration" | "generator_function_declaration"
            ) && let Some(name) = child.child_by_field_name("name")
            {
                env.insert(
                    self.file(frame.file).text(name).to_owned(),
                    Val::of(Kind::Func(frame.file, child)),
                );
            }
        }
    }

    /// Runs a statement. Returns true when control does not continue past it.
    pub fn exec(&mut self, node: Node<'t>, env: &mut Env<'t>, frame: &mut Frame<'t>) -> bool {
        self.syntax_depth += 1;
        self.steps += 1;
        let result = if self.over_budget(frame.file) {
            false
        } else {
            self.exec_inner(node, env, frame)
        };
        self.syntax_depth -= 1;
        result
    }

    fn exec_inner(&mut self, node: Node<'t>, env: &mut Env<'t>, frame: &mut Frame<'t>) -> bool {
        match node.kind() {
            "program" | "statement_block" => {
                self.hoist(node, env, frame);
                for child in named(node) {
                    if self.exec(child, env, frame) {
                        return true;
                    }
                }
                false
            }
            "lexical_declaration" | "variable_declaration" => {
                for declarator in named(node) {
                    let Some(name) = declarator.child_by_field_name("name") else {
                        continue;
                    };
                    let value = declarator
                        .child_by_field_name("value")
                        .map(|v| self.eval(v, env, frame))
                        .unwrap_or_default();
                    self.bind(name, value, env, frame);
                }
                false
            }
            "expression_statement" => {
                if let Some(expr) = first_named(node) {
                    self.eval(expr, env, frame);
                }
                false
            }
            "return_statement" => {
                if let Some(expr) = first_named(node) {
                    let mut value = self.eval(expr, env, frame);
                    if value.taint.is_some() {
                        let step = self.step(frame.file, node, "returned from the function");
                        if let Some(t) = &mut value.taint {
                            t.step(step);
                        }
                    }
                    frame.returns = std::mem::take(&mut frame.returns).union(value);
                }
                true
            }
            "throw_statement" => {
                if let Some(expr) = first_named(node) {
                    self.eval(expr, env, frame);
                }
                true
            }
            "break_statement" | "continue_statement" => true,
            "if_statement" => self.exec_if(node, env, frame),
            "try_statement" => {
                let mut ends = node
                    .child_by_field_name("body")
                    .is_some_and(|b| self.exec(b, env, frame));
                if let Some(handler) = node.child_by_field_name("handler")
                    && let Some(body) = handler.child_by_field_name("body")
                {
                    let mut other = env.clone();
                    ends &= self.exec(body, &mut other, frame);
                    *env = merge(std::mem::take(env), other);
                }
                if let Some(finally) = node.child_by_field_name("finalizer")
                    && let Some(body) = finally.child_by_field_name("body")
                {
                    self.exec(body, env, frame);
                }
                ends
            }
            "switch_statement" => {
                if let Some(value) = node.child_by_field_name("value") {
                    self.eval(value, env, frame);
                }
                let start = env.clone();
                if let Some(body) = node.child_by_field_name("body") {
                    for case in named(body) {
                        let mut branch = start.clone();
                        let value = case.child_by_field_name("value");
                        for statement in named(case) {
                            if Some(statement) != value && self.exec(statement, &mut branch, frame)
                            {
                                break;
                            }
                        }
                        *env = merge(std::mem::take(env), branch);
                    }
                }
                false
            }
            "for_in_statement" => {
                let right = node
                    .child_by_field_name("right")
                    .map(|r| self.eval(r, env, frame))
                    .unwrap_or_default();
                if let Some(left) = node.child_by_field_name("left") {
                    self.bind(left, Val::tainted(right.taint), env, frame);
                }
                if let Some(body) = node.child_by_field_name("body") {
                    self.exec(body, env, frame);
                }
                false
            }
            "for_statement" | "while_statement" | "do_statement" => {
                for child in named(node) {
                    if child.kind().ends_with("statement") || child.kind().ends_with("declaration")
                    {
                        self.exec(child, env, frame);
                    } else {
                        self.eval(child, env, frame);
                    }
                }
                false
            }
            "function_declaration" | "generator_function_declaration" => false,
            "class_declaration" => {
                if let Some(name) = node.child_by_field_name("name") {
                    let class = self.class_value(node, frame);
                    env.insert(self.file(frame.file).text(name).to_owned(), class);
                }
                false
            }
            "export_statement" => {
                self.export_statement(node, env, frame);
                false
            }
            "import_statement" => {
                self.import_statement(node, env, frame);
                false
            }
            _ => {
                for child in named(node) {
                    self.exec(child, env, frame);
                }
                false
            }
        }
    }

    fn exec_if(&mut self, node: Node<'t>, env: &mut Env<'t>, frame: &mut Frame<'t>) -> bool {
        let Some(condition) = node.child_by_field_name("condition") else {
            return false;
        };
        self.eval(condition, env, frame);
        let mut yes = env.clone();
        self.assume(condition, true, &mut yes, frame);
        let mut no = env.clone();
        self.assume(condition, false, &mut no, frame);

        let yes_ends = node
            .child_by_field_name("consequence")
            .is_some_and(|c| self.exec(c, &mut yes, frame));
        let no_ends = node
            .child_by_field_name("alternative")
            .and_then(first_named)
            .is_some_and(|a| self.exec(a, &mut no, frame));
        match (yes_ends, no_ends) {
            (true, true) => true,
            (true, false) => {
                *env = no;
                false
            }
            (false, true) => {
                *env = yes;
                false
            }
            (false, false) => {
                *env = merge(yes, no);
                false
            }
        }
    }

    fn class_value(&mut self, node: Node<'t>, frame: &Frame<'t>) -> Val<'t> {
        let mut methods = BTreeMap::new();
        if let Some(body) = node.child_by_field_name("body") {
            for member in named(body) {
                if member.kind() == "method_definition"
                    && let Some(name) = member.child_by_field_name("name")
                {
                    methods.insert(
                        self.file(frame.file).text(name).to_owned(),
                        Val::of(Kind::Func(frame.file, member)),
                    );
                }
            }
        }
        Val::of(Kind::Object(Rc::new(methods)))
    }

    fn set_export(frame: &mut Frame<'t>, name: &str, value: Val<'t>) {
        let mut map = match &frame.exports.kind {
            Kind::Object(map) => (**map).clone(),
            _ => BTreeMap::new(),
        };
        map.insert(name.to_owned(), value);
        frame.exports = Val::of(Kind::Object(Rc::new(map)));
    }

    fn export_statement(&mut self, node: Node<'t>, env: &mut Env<'t>, frame: &mut Frame<'t>) {
        let file = self.file(frame.file);
        let is_default = file
            .text(node)
            .trim_start_matches("export")
            .trim_start()
            .starts_with("default");
        if let Some(declaration) = node.child_by_field_name("declaration") {
            self.hoist(node, env, frame);
            self.exec(declaration, env, frame);
            let mut names = Vec::new();
            match declaration.child_by_field_name("name") {
                Some(name) => names.push(file.text(name).to_owned()),
                None => {
                    for declarator in named(declaration) {
                        if let Some(name) = declarator.child_by_field_name("name") {
                            names.push(file.text(name).to_owned());
                        }
                    }
                }
            }
            for name in names {
                let value = env.get(&name).cloned().unwrap_or_default();
                let exported = if is_default { "default" } else { &name };
                Self::set_export(frame, exported, value);
            }
        } else if let Some(value) = node.child_by_field_name("value") {
            let value = self.eval(value, env, frame);
            Self::set_export(frame, "default", value);
        } else {
            for clause in named(node) {
                for specifier in named(clause) {
                    let Some(name) = specifier.child_by_field_name("name") else {
                        continue;
                    };
                    let alias = specifier.child_by_field_name("alias").unwrap_or(name);
                    let value = env.get(file.text(name)).cloned().unwrap_or_default();
                    Self::set_export(frame, file.text(alias), value);
                }
            }
        }
    }

    fn import_statement(&mut self, node: Node<'t>, env: &mut Env<'t>, frame: &mut Frame<'t>) {
        let file = self.file(frame.file);
        let Some(spec) = node
            .child_by_field_name("source")
            .and_then(|s| string_value(file, s))
        else {
            return;
        };
        let Some(module) = self.import(frame.file, &spec) else {
            return;
        };
        let mut bound: Vec<(String, Option<String>)> = Vec::new();
        for clause in named(node) {
            if clause.kind() != "import_clause" {
                continue;
            }
            for part in named(clause) {
                match part.kind() {
                    "identifier" => {
                        bound.push((file.text(part).to_owned(), Some("default".into())))
                    }
                    "namespace_import" => {
                        if let Some(name) = first_named(part) {
                            bound.push((file.text(name).to_owned(), None));
                        }
                    }
                    "named_imports" => {
                        for specifier in named(part) {
                            let Some(name) = specifier.child_by_field_name("name") else {
                                continue;
                            };
                            let alias = specifier.child_by_field_name("alias").unwrap_or(name);
                            bound.push((
                                file.text(alias).to_owned(),
                                Some(file.text(name).to_owned()),
                            ));
                        }
                    }
                    _ => {}
                }
            }
        }
        for (local, imported) in bound {
            let value = match (&module, imported) {
                (Module::File(index), Some(name)) => {
                    let found = self.export(*index, &name);
                    if name == "default" && matches!(found.kind, Kind::Other) {
                        self.exports_of(*index)
                    } else {
                        found
                    }
                }
                (Module::File(index), None) => self.exports_of(*index),
                (Module::Named(package), Some(name)) if name != "default" => {
                    Val::of(Kind::Member(package.clone(), name))
                }
                (module, _) => Val::of(Kind::Module(module.clone())),
            };
            env.insert(local, value);
        }
    }

    /// Binds a pattern (a name or a destructuring) to a value.
    pub fn bind(
        &mut self,
        pattern: Node<'t>,
        mut value: Val<'t>,
        env: &mut Env<'t>,
        frame: &mut Frame<'t>,
    ) {
        let file = self.file(frame.file);
        match pattern.kind() {
            "identifier" | "shorthand_property_identifier_pattern" => {
                let name = file.text(pattern);
                if value.taint.is_some() {
                    let step = self.step(frame.file, pattern, format!("stored in `{name}`"));
                    if let Some(t) = &mut value.taint {
                        t.step(step);
                    }
                }
                env.retain(|k, _| !k.starts_with(&format!("{name}.")));
                env.insert(name.to_owned(), value);
            }
            "object_pattern" => {
                for part in named(pattern) {
                    match part.kind() {
                        "shorthand_property_identifier_pattern" => {
                            let field =
                                self.property(&value, file.text(part), part, env, frame.file);
                            self.bind(part, field, env, frame);
                        }
                        "pair_pattern" => {
                            let key = part.child_by_field_name("key");
                            let target = part.child_by_field_name("value");
                            if let (Some(key), Some(target)) = (key, target) {
                                let name = file.text(key).trim_matches(['"', '\'']);
                                let field = self.property(&value, name, part, env, frame.file);
                                self.bind(target, field, env, frame);
                            }
                        }
                        "object_assignment_pattern" => {
                            let left = part.child_by_field_name("left");
                            let right = part.child_by_field_name("right");
                            if let Some(left) = left {
                                let field =
                                    self.property(&value, file.text(left), part, env, frame.file);
                                let fallback =
                                    right.map(|r| self.eval(r, env, frame)).unwrap_or_default();
                                self.bind(left, field.union(fallback), env, frame);
                            }
                        }
                        "rest_pattern" => {
                            if let Some(target) = first_named(part) {
                                self.bind(target, value.clone(), env, frame);
                            }
                        }
                        _ => {}
                    }
                }
            }
            "array_pattern" => {
                for part in named(pattern) {
                    self.bind(part, Val::tainted(value.taint.clone()), env, frame);
                }
            }
            "assignment_pattern" => {
                let fallback = pattern
                    .child_by_field_name("right")
                    .map(|r| self.eval(r, env, frame))
                    .unwrap_or_default();
                if let Some(left) = pattern.child_by_field_name("left") {
                    let value = value.union(fallback);
                    self.bind(left, value, env, frame);
                }
            }
            "rest_pattern" => {
                if let Some(target) = first_named(pattern) {
                    self.bind(target, value, env, frame);
                }
            }
            "member_expression" | "subscript_expression" => {
                self.assign_member(pattern, value, env, frame);
            }
            "lexical_declaration" | "variable_declaration" => {}
            _ => {}
        }
    }

    fn assign_member(
        &mut self,
        target: Node<'t>,
        value: Val<'t>,
        env: &mut Env<'t>,
        frame: &mut Frame<'t>,
    ) {
        let file = self.file(frame.file);
        let text = file.text(target);
        if text == "module.exports" {
            frame.exports = value;
            return;
        }
        if let Some(name) = text
            .strip_prefix("module.exports.")
            .or_else(|| text.strip_prefix("exports."))
        {
            Self::set_export(frame, name, value);
            return;
        }
        let object = target.child_by_field_name("object");
        let property = target.child_by_field_name("property");
        if let (Some(object), Some(property)) = (object, property) {
            if object.kind() == "identifier" {
                let name = file.text(object);
                if let Some(holder) = env.get_mut(name)
                    && let Kind::Object(map) = &holder.kind
                {
                    let mut map = (**map).clone();
                    map.insert(file.text(property).to_owned(), value.clone());
                    holder.kind = Kind::Object(Rc::new(map));
                }
            }
            env.insert(text.to_owned(), value);
        } else if let Some(object) = object
            && object.kind() == "identifier"
            && value.taint.is_some()
        {
            // `cache[key] = input` taints what is read back from `cache`.
            let holder = env.entry(file.text(object).to_owned()).or_default();
            holder.taint = join(holder.taint.take(), value.taint);
        }
    }

    /// Reads `object.name`.
    pub fn property(
        &mut self,
        object: &Val<'t>,
        name: &str,
        node: Node<'t>,
        env: &Env<'t>,
        file: usize,
    ) -> Val<'t> {
        match &object.kind {
            Kind::Request => {
                if !INPUT_PROPS.contains(&name) {
                    return Val::default();
                }
                if let Some(known) = env.get(&format!("req.{name}")) {
                    return known.clone();
                }
                let mut bits = class::ALL;
                // Only a parsed query string or body can carry objects.
                if !matches!(name, "body" | "query") {
                    bits &= !class::NOSQL;
                }
                let source = format!("req.{name}");
                let step = self.step(file, node, format!("request input `{source}`"));
                Val::tainted(Some(Taint {
                    bits,
                    steps: vec![step],
                    source,
                    text: String::new(),
                    resolved: false,
                    container: matches!(name, "body" | "query" | "params" | "headers" | "cookies"),
                }))
            }
            Kind::Object(map) => match map.get(name) {
                Some(v) => v.clone(),
                None => Val::tainted(object.taint.clone()),
            },
            Kind::Module(Module::File(index)) => {
                let index = *index;
                self.export(index, name)
            }
            Kind::Module(Module::Named(package)) => {
                Val::of(Kind::Member(package.clone(), name.to_owned()))
            }
            Kind::Member(package, member) => {
                Val::of(Kind::Member(package.clone(), format!("{member}.{name}")))
            }
            _ => {
                if matches!(name, "length" | "size") {
                    return Val::default();
                }
                let mut taint = object.taint.clone();
                if let Some(t) = &mut taint
                    && t.container
                {
                    t.container = false;
                    t.source = name.to_owned();
                }
                Val::tainted(taint)
            }
        }
    }

    /// What an expression could hold. This reads the syntax tree only: nothing
    /// from the analyzed project is ever executed.
    pub fn eval(&mut self, node: Node<'t>, env: &mut Env<'t>, frame: &mut Frame<'t>) -> Val<'t> {
        self.syntax_depth += 1;
        self.steps += 1;
        let result = if self.over_budget(frame.file) {
            Val::default()
        } else {
            self.eval_inner(node, env, frame)
        };
        self.syntax_depth -= 1;
        result
    }

    fn eval_inner(&mut self, node: Node<'t>, env: &mut Env<'t>, frame: &mut Frame<'t>) -> Val<'t> {
        let file = self.file(frame.file);
        match node.kind() {
            "identifier" => {
                let name = file.text(node);
                match env.get(name) {
                    Some(v) => v.clone(),
                    None if REQUEST_NAMES.contains(&name) => Val::of(Kind::Request),
                    None => Val::default(),
                }
            }
            "string" => Val::of(Kind::Literal(string_value(file, node).unwrap_or_default())),
            "regex" => Val::of(Kind::Regex(
                node.child_by_field_name("pattern")
                    .map(|p| file.text(p).to_owned())
                    .unwrap_or_default(),
            )),
            "template_string" => self.template(node, env, frame),
            "object" => self.object(node, env, frame),
            "array" => {
                let mut taint = None;
                for child in named(node) {
                    taint = join(taint, self.eval(child, env, frame).taint);
                }
                Val {
                    taint,
                    kind: Kind::Array,
                }
            }
            "member_expression" => {
                let path = file.text(node);
                if let Some(known) = env.get(path) {
                    return known.clone();
                }
                if path.starts_with("process.env") {
                    return Val::default();
                }
                let Some(object) = node.child_by_field_name("object") else {
                    return Val::default();
                };
                let value = self.eval(object, env, frame);
                let name = node
                    .child_by_field_name("property")
                    .map(|p| file.text(p))
                    .unwrap_or_default();
                self.property(&value, name, node, env, frame.file)
            }
            "subscript_expression" => {
                if let Some(known) = env.get(file.text(node)) {
                    return known.clone();
                }
                let Some(object) = node.child_by_field_name("object") else {
                    return Val::default();
                };
                let value = self.eval(object, env, frame);
                let index = node.child_by_field_name("index");
                if let Some(name) = index.and_then(|i| string_value(file, i)) {
                    return self.property(&value, &name, node, env, frame.file);
                }
                if let Some(index) = index {
                    self.eval(index, env, frame);
                }
                let mut taint = value.taint;
                if let Some(t) = &mut taint {
                    t.container = false;
                }
                Val::tainted(taint)
            }
            "call_expression" => self.call(node, env, frame),
            "new_expression" => self.construct(node, env, frame),
            "await_expression"
            | "parenthesized_expression"
            | "non_null_expression"
            | "as_expression"
            | "satisfies_expression"
            | "type_assertion"
            | "spread_element"
            | "yield_expression" => first_named(node)
                .map(|c| self.eval(c, env, frame))
                .unwrap_or_default(),
            "sequence_expression" => {
                let mut last = Val::default();
                for child in named(node) {
                    last = self.eval(child, env, frame);
                }
                last
            }
            "binary_expression" => {
                let operator = node
                    .child_by_field_name("operator")
                    .map(|o| file.text(o))
                    .unwrap_or_default();
                let left = node
                    .child_by_field_name("left")
                    .map(|n| self.eval(n, env, frame))
                    .unwrap_or_default();
                let right = node
                    .child_by_field_name("right")
                    .map(|n| self.eval(n, env, frame))
                    .unwrap_or_default();
                match operator {
                    "+" => concat(left, right),
                    "||" | "??" => left.union(right),
                    "&&" => right,
                    _ => Val::default(),
                }
            }
            "unary_expression" | "update_expression" => {
                for child in named(node) {
                    self.eval(child, env, frame);
                }
                Val::default()
            }
            "ternary_expression" => {
                let Some(condition) = node.child_by_field_name("condition") else {
                    return Val::default();
                };
                self.eval(condition, env, frame);
                let mut yes = env.clone();
                self.assume(condition, true, &mut yes, frame);
                let mut no = env.clone();
                self.assume(condition, false, &mut no, frame);
                let a = node
                    .child_by_field_name("consequence")
                    .map(|n| self.eval(n, &mut yes, frame))
                    .unwrap_or_default();
                let b = node
                    .child_by_field_name("alternative")
                    .map(|n| self.eval(n, &mut no, frame))
                    .unwrap_or_default();
                a.union(b)
            }
            "assignment_expression" => {
                let value = node
                    .child_by_field_name("right")
                    .map(|r| self.eval(r, env, frame))
                    .unwrap_or_default();
                if let Some(left) = node.child_by_field_name("left") {
                    self.bind(left, value.clone(), env, frame);
                }
                value
            }
            "augmented_assignment_expression" => {
                let value = node
                    .child_by_field_name("right")
                    .map(|r| self.eval(r, env, frame))
                    .unwrap_or_default();
                let Some(left) = node.child_by_field_name("left") else {
                    return value;
                };
                let old = self.eval(left, env, frame);
                let joined = concat(old, value);
                self.bind(left, joined.clone(), env, frame);
                joined
            }
            "arrow_function" | "function_expression" | "generator_function" => {
                Val::of(Kind::Func(frame.file, node))
            }
            "class" => self.class_value(node, frame),
            _ => Val::default(),
        }
    }

    fn template(&mut self, node: Node<'t>, env: &mut Env<'t>, frame: &mut Frame<'t>) -> Val<'t> {
        let file = self.file(frame.file);
        let mut taint: Option<Taint> = None;
        let mut text = String::new();
        // Fixed text before the first substitution, which can pin a URL's host.
        let mut head: Option<String> = None;
        for child in named(node) {
            if child.kind() != "template_substitution" {
                text.push_str(file.text(child));
                continue;
            }
            head.get_or_insert_with(|| text.clone());
            let Some(inner) = first_named(child) else {
                continue;
            };
            let value = self.eval(inner, env, frame);
            text.push_str(value.text());
            text = cap_text(text);
            taint = join(taint, stringified(value).taint);
        }
        if head.is_none() {
            return Val::of(Kind::Literal(cap_text(text)));
        }
        let mut value = Val::tainted(taint);
        if let Some(t) = &mut value.taint {
            t.text = cap_text(text);
        }
        pin_url(value, head.as_deref().unwrap_or_default())
    }

    fn object(&mut self, node: Node<'t>, env: &mut Env<'t>, frame: &mut Frame<'t>) -> Val<'t> {
        let file = self.file(frame.file);
        let mut map = BTreeMap::new();
        let mut taint = None;
        for child in named(node) {
            let (key, value) = match child.kind() {
                "pair" => {
                    let key = child
                        .child_by_field_name("key")
                        .map(|k| file.text(k).trim_matches(['"', '\'']).to_owned())
                        .unwrap_or_default();
                    let value = child
                        .child_by_field_name("value")
                        .map(|v| self.eval(v, env, frame))
                        .unwrap_or_default();
                    (key, value)
                }
                "shorthand_property_identifier" => {
                    let name = file.text(child).to_owned();
                    let value = env.get(&name).cloned().unwrap_or_default();
                    (name, value)
                }
                "method_definition" => {
                    let name = child
                        .child_by_field_name("name")
                        .map(|n| file.text(n).to_owned())
                        .unwrap_or_default();
                    (name, Val::of(Kind::Func(frame.file, child)))
                }
                "spread_element" => {
                    let value = first_named(child)
                        .map(|c| self.eval(c, env, frame))
                        .unwrap_or_default();
                    taint = join(taint, value.taint.clone());
                    if let Kind::Object(other) = &value.kind {
                        map.extend(other.iter().map(|(k, v)| (k.clone(), v.clone())));
                    }
                    continue;
                }
                _ => continue,
            };
            taint = join(taint, value.taint.clone());
            map.insert(key, value);
        }
        Val {
            taint,
            kind: Kind::Object(Rc::new(map)),
        }
    }
}

/// Turning a value into a string removes its ability to be a query object.
pub(crate) fn stringified<'t>(value: Val<'t>) -> Val<'t> {
    let mut value = value.clear(class::NOSQL);
    if let Some(t) = &mut value.taint {
        t.container = false;
    }
    value
}

/// A fixed `scheme://host/` or local `/path` before the input decides where a
/// request or redirect goes, whatever follows.
fn pin_url<'t>(value: Val<'t>, head: &str) -> Val<'t> {
    let pinned_host = head
        .split_once("://")
        .is_some_and(|(_, rest)| rest.contains('/'));
    let local_path = head.len() > 1 && head.starts_with('/') && !head.starts_with("//");
    if pinned_host || local_path {
        value.clear(class::SSRF | class::REDIRECT)
    } else {
        value
    }
}

fn concat<'t>(left: Val<'t>, right: Val<'t>) -> Val<'t> {
    if left.taint.is_none() && right.taint.is_none() {
        return match (&left.kind, &right.kind) {
            (Kind::Literal(a), Kind::Literal(b)) => {
                Val::of(Kind::Literal(cap_text(format!("{a}{b}"))))
            }
            // Keep the fixed part, so that `"SELECT " + columns` still reads as SQL.
            (Kind::Literal(a), _) => Val::of(Kind::Literal(a.clone())),
            _ => Val::default(),
        };
    }
    let head = match &left.kind {
        Kind::Literal(s) => s.clone(),
        _ => left.text().to_owned(),
    };
    let text = cap_text(format!("{}{}", left.text(), right.text()));
    let left_first = left.taint.is_none() || !left.text().is_empty();
    let mut taint = join(stringified(left).taint, stringified(right).taint);
    if let Some(t) = &mut taint {
        t.text = text;
    }
    let value = Val::tainted(taint);
    if left_first {
        pin_url(value, &head)
    } else {
        value
    }
}
