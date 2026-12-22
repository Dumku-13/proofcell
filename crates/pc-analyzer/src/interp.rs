//! A small static interpreter. It "runs" modules far enough to know which objects are
//! Express apps and routers, and what gets registered on them, in order. Anything it
//! cannot work out becomes `Unknown`, and whatever depends on it is left out.

use pc_js::{Import, SourceFile};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use tree_sitter::Node;

pub(crate) type FileId = usize;
pub(crate) type ScopeId = usize;
pub(crate) type ObjId = usize;

const MAX_DEPTH: u32 = 24;
const MAX_CALLS: u32 = 20_000;
// Budgets so that hostile or generated code cannot exhaust memory or the stack.
const MAX_STEPS: u32 = 1_000_000;
const MAX_NESTING: u32 = 64;
const MAX_STRING: usize = 8 * 1024;
/// Total elements of an array, nested ones included.
const MAX_ARRAY: usize = 1_000;
const MAX_ARRAY_DEPTH: usize = 8;
/// Text held by one array, and by all values copied during a whole analysis.
const MAX_ARRAY_BYTES: usize = 64 * 1024;
const MAX_COPIED_BYTES: usize = 64 * 1024 * 1024;
const MAX_WRAPPED: usize = 8;
const MAX_PACKAGE: usize = 200;
const MAX_OBJECTS: usize = 100_000;
const MAX_LAYERS: u32 = 5_000;
pub(crate) const METHODS: [&str; 7] = ["get", "post", "put", "patch", "delete", "head", "options"];
const ALL_EXPANDS_TO: [&str; 5] = ["GET", "POST", "PUT", "PATCH", "DELETE"];

#[derive(Clone, Copy)]
pub(crate) struct Func<'a> {
    pub file: FileId,
    pub node: Node<'a>,
    pub scope: ScopeId,
    pub this: Option<ObjId>,
}

#[derive(Clone)]
pub(crate) enum Value<'a> {
    Unknown,
    Str(String),
    Array(Vec<Item<'a>>),
    Obj(ObjId),
    Func(Func<'a>),
    /// The result of a call that was handed functions, e.g. `asyncHandler(fn)`.
    Wrapped(Vec<Func<'a>>),
    Class(Func<'a>),
    /// An npm package or a member of one: `express`, `express.Router`, `express.json`.
    Package(String),
}

/// One argument of `use` or a route method.
#[derive(Clone)]
pub(crate) struct Item<'a> {
    pub name: Option<String>,
    pub value: Value<'a>,
}

impl<'a> Item<'a> {
    /// The functions that run when this item handles a request.
    pub fn funcs(&self) -> Vec<Func<'a>> {
        match &self.value {
            Value::Func(f) => vec![*f],
            Value::Wrapped(fs) => fs.clone(),
            _ => Vec::new(),
        }
    }
}

pub(crate) enum Layer<'a> {
    Use {
        paths: Vec<String>,
        items: Vec<Item<'a>>,
        file: FileId,
    },
    Route {
        method: &'static str,
        paths: Vec<String>,
        items: Vec<Item<'a>>,
        file: FileId,
        line: u32,
    },
}

pub(crate) struct Router<'a> {
    pub is_app: bool,
    pub file: FileId,
    pub layers: Vec<Layer<'a>>,
    pub mounted: bool,
}

pub(crate) enum Object<'a> {
    Plain(BTreeMap<String, Value<'a>>),
    Router(Router<'a>),
    /// What `router.route(path)` returns.
    Route {
        router: ObjId,
        paths: Vec<String>,
    },
}

struct Scope<'a> {
    vars: HashMap<String, Value<'a>>,
    parent: Option<ScopeId>,
    this: Option<ObjId>,
}

pub(crate) struct Interp<'a> {
    pub root: &'a Path,
    pub files: &'a [SourceFile],
    pub ids: HashMap<&'a str, FileId>,
    pub objects: Vec<Object<'a>>,
    scopes: Vec<Scope<'a>>,
    /// The `module` object of every module that has started.
    modules: HashMap<FileId, ObjId>,
    invoked: HashSet<(FileId, usize)>,
    depth: u32,
    calls: u32,
    steps: u32,
    copied: usize,
    /// Nested blocks and module loads, both of which recurse.
    nesting: u32,
    layers: u32,
}

fn key_of(f: &Func<'_>) -> (FileId, usize) {
    (f.file, f.node.start_byte())
}

pub(crate) fn named<'t>(node: Node<'t>) -> Vec<Node<'t>> {
    node.named_children(&mut node.walk())
        .filter(|c| c.kind() != "comment")
        .collect()
}

pub(crate) fn field<'t>(node: Node<'t>, name: &str) -> Option<Node<'t>> {
    node.child_by_field_name(name)
}

/// Strips wrappers that do not change the value: parentheses, `await`, TS casts.
pub(crate) fn unwrap_expr(mut node: Node<'_>) -> Node<'_> {
    loop {
        match node.kind() {
            "parenthesized_expression"
            | "await_expression"
            | "as_expression"
            | "satisfies_expression"
            | "non_null_expression"
            | "instantiation_expression" => match named(node).first() {
                Some(inner) => node = *inner,
                None => return node,
            },
            "type_assertion" => match named(node).last() {
                Some(inner) => node = *inner,
                None => return node,
            },
            _ => return node,
        }
    }
}

pub(crate) fn is_function_kind(kind: &str) -> bool {
    matches!(
        kind,
        "arrow_function"
            | "function_expression"
            | "function_declaration"
            | "generator_function"
            | "generator_function_declaration"
            | "method_definition"
    )
}

/// The parameter patterns of a function, TS wrappers removed.
pub(crate) fn param_patterns(node: Node<'_>) -> Vec<Node<'_>> {
    if let Some(single) = field(node, "parameter") {
        return vec![single];
    }
    let Some(list) = field(node, "parameters") else {
        return Vec::new();
    };
    named(list)
        .into_iter()
        .filter_map(|p| match p.kind() {
            "required_parameter" | "optional_parameter" => field(p, "pattern"),
            _ => Some(p),
        })
        // TS allows a fake `this` parameter.
        .filter(|p| p.kind() != "this")
        .collect()
}

impl<'a> Interp<'a> {
    pub fn new(root: &'a Path, files: &'a [SourceFile]) -> Self {
        Self {
            root,
            files,
            ids: files
                .iter()
                .enumerate()
                .map(|(i, f)| (f.path.as_str(), i))
                .collect(),
            objects: Vec::new(),
            scopes: Vec::new(),
            modules: HashMap::new(),
            invoked: HashSet::new(),
            depth: 0,
            calls: 0,
            steps: 0,
            copied: 0,
            nesting: 0,
            layers: 0,
        }
    }

    fn text(&self, file: FileId, node: Node<'_>) -> &'a str {
        let files: &'a [SourceFile] = self.files;
        files[file]
            .source
            .get(node.byte_range())
            .unwrap_or_default()
    }

    fn add(&mut self, object: Object<'a>) -> ObjId {
        self.objects.push(object);
        self.objects.len() - 1
    }

    fn new_scope(&mut self, parent: Option<ScopeId>, this: Option<ObjId>) -> ScopeId {
        self.scopes.push(Scope {
            vars: HashMap::new(),
            parent,
            this,
        });
        self.scopes.len() - 1
    }

    fn declare(&mut self, scope: ScopeId, name: &str, value: Value<'a>) {
        self.scopes[scope].vars.insert(name.to_owned(), value);
    }

    pub fn lookup(&self, mut scope: ScopeId, name: &str) -> Value<'a> {
        loop {
            if let Some(value) = self.scopes[scope].vars.get(name) {
                return value.clone();
            }
            match self.scopes[scope].parent {
                Some(parent) => scope = parent,
                None => return Value::Unknown,
            }
        }
    }

    fn assign(&mut self, scope: ScopeId, name: &str, value: Value<'a>) {
        let mut at = scope;
        loop {
            if self.scopes[at].vars.contains_key(name) {
                break;
            }
            match self.scopes[at].parent {
                Some(parent) => at = parent,
                None => break,
            }
        }
        self.declare(at, name, value);
    }

    fn property(&self, object: &Value<'a>, name: &str) -> Value<'a> {
        match object {
            Value::Obj(id) => match &self.objects[*id] {
                Object::Plain(map) => map.get(name).cloned().unwrap_or(Value::Unknown),
                _ => Value::Unknown,
            },
            Value::Package(p) if p.len() + name.len() < MAX_PACKAGE => {
                Value::Package(format!("{p}.{name}"))
            }
            _ => Value::Unknown,
        }
    }

    fn set_property(&mut self, object: &Value<'a>, name: &str, value: Value<'a>) {
        if let Value::Obj(id) = object
            && let Object::Plain(map) = &mut self.objects[*id]
        {
            map.insert(name.to_owned(), value);
        }
    }

    /// Runs a module once and returns its `module` object. A cycle sees the partial one.
    pub fn run_module(&mut self, file: FileId) -> ObjId {
        if let Some(id) = self.modules.get(&file) {
            return *id;
        }
        // Too deep a chain of requires: the caller sees an empty module, and the
        // module still runs later from the top.
        if self.nesting >= MAX_NESTING {
            return self.add(Object::Plain(BTreeMap::new()));
        }
        self.nesting += 1;
        let exports = self.add(Object::Plain(BTreeMap::new()));
        let module = self.add(Object::Plain(BTreeMap::from([(
            "exports".to_owned(),
            Value::Obj(exports),
        )])));
        self.modules.insert(file, module);

        let scope = self.new_scope(None, None);
        self.declare(scope, "module", Value::Obj(module));
        self.declare(scope, "exports", Value::Obj(exports));
        self.declare(scope, "require", Value::Unknown);

        let program = self.files[file].tree.root_node();
        let statements = named(program);
        self.hoist(file, &statements, scope);
        // ES imports run before the rest of the module.
        for node in statements.iter().filter(|n| n.kind() == "import_statement") {
            self.import(file, *node, scope);
        }
        for node in &statements {
            if node.kind() != "import_statement" {
                self.exec(file, *node, scope, &mut None);
            }
        }
        // `export { a, b }` may name things declared further down.
        for node in &statements {
            if node.kind() == "export_statement" {
                self.export_clause(file, *node, scope);
            }
        }
        self.nesting -= 1;
        module
    }

    /// The value `require` would give for a module that has started.
    pub fn exports_of(&mut self, file: FileId) -> Value<'a> {
        let module = self.run_module(file);
        self.property(&Value::Obj(module), "exports")
    }

    fn require(&mut self, from: FileId, specifier: &str) -> Value<'a> {
        let path = &self.files[from].path;
        match pc_js::resolve(self.root, path, specifier) {
            Import::File(target) => match self.ids.get(target.as_str()).copied() {
                Some(id) => self.exports_of(id),
                None => Value::Unknown,
            },
            Import::Package(name) => Value::Package(name),
            Import::Builtin(name) => Value::Package(format!("node:{name}")),
            Import::Missing(_) => Value::Unknown,
        }
    }

    /// A default import: the `default` export, or the whole module for CommonJS.
    fn default_of(&mut self, module: Value<'a>) -> Value<'a> {
        match self.property(&module, "default") {
            Value::Unknown => module,
            Value::Package(p) if p.ends_with(".default") => module,
            other => other,
        }
    }

    fn named_of(&mut self, module: Value<'a>, name: &str) -> Value<'a> {
        if name == "default" {
            self.default_of(module)
        } else {
            self.property(&module, name)
        }
    }

    fn source_string(&self, file: FileId, node: Node<'a>) -> Option<String> {
        pc_js::string_value(&self.files[file], node)
    }

    fn import(&mut self, file: FileId, node: Node<'a>, scope: ScopeId) {
        // `import type` brings in nothing at run time.
        if node.child(1).is_some_and(|c| c.kind() == "type") {
            return;
        }
        for child in named(node) {
            if child.kind() == "import_require_clause" {
                let parts = named(child);
                let source = field(child, "source").or_else(|| parts.last().copied());
                if let (Some(name), Some(source)) = (parts.first(), source)
                    && let Some(spec) = self.source_string(file, source)
                {
                    let value = self.require(file, &spec);
                    self.declare(scope, self.text(file, *name), value);
                }
                return;
            }
        }
        let Some(spec) = field(node, "source").and_then(|s| self.source_string(file, s)) else {
            return;
        };
        let module = self.require(file, &spec);
        let Some(clause) = named(node)
            .into_iter()
            .find(|c| c.kind() == "import_clause")
        else {
            return;
        };
        for part in named(clause) {
            match part.kind() {
                "identifier" => {
                    let value = self.default_of(module.clone());
                    self.declare(scope, self.text(file, part), value);
                }
                "namespace_import" => {
                    if let Some(name) = named(part).first() {
                        self.declare(scope, self.text(file, *name), module.clone());
                    }
                }
                "named_imports" => {
                    for spec in named(part) {
                        let Some(name) = field(spec, "name") else {
                            continue;
                        };
                        let local = field(spec, "alias").unwrap_or(name);
                        let value = self.named_of(module.clone(), self.text(file, name));
                        self.declare(scope, self.text(file, local), value);
                    }
                }
                _ => {}
            }
        }
    }

    fn export(&mut self, scope: ScopeId, name: &str, value: Value<'a>) {
        let module = self.lookup(scope, "module");
        let exports = self.property(&module, "exports");
        self.set_property(&exports, name, value);
    }

    fn export_statement(&mut self, file: FileId, node: Node<'a>, scope: ScopeId) {
        let mut cursor = node.walk();
        let tokens: Vec<&str> = node.children(&mut cursor).map(|c| c.kind()).collect();
        let is_default = tokens.contains(&"default");
        if let Some(declaration) = field(node, "declaration") {
            self.exec(file, declaration, scope, &mut None);
            match declaration.kind() {
                "lexical_declaration" | "variable_declaration" => {
                    for d in named(declaration) {
                        if let Some(name) = field(d, "name").filter(|n| n.kind() == "identifier") {
                            let name = self.text(file, name);
                            let value = self.lookup(scope, name);
                            self.export(scope, name, value);
                        }
                    }
                }
                _ => {
                    if let Some(name) = field(declaration, "name") {
                        let name = self.text(file, name);
                        let value = self.lookup(scope, name);
                        self.export(scope, if is_default { "default" } else { name }, value);
                    }
                }
            }
        } else if let Some(value) = field(node, "value") {
            let value = self.eval(file, value, scope);
            self.export(scope, "default", value);
        } else if tokens.contains(&"=") {
            // TS `export = x`
            if let Some(expr) = named(node).first() {
                let value = self.eval(file, *expr, scope);
                let module = self.lookup(scope, "module");
                self.set_property(&module, "exports", value);
            }
        }
    }

    /// `export { a as b }`, `export { a } from`, `export * from`.
    fn export_clause(&mut self, file: FileId, node: Node<'a>, scope: ScopeId) {
        if field(node, "declaration").is_some() || field(node, "value").is_some() {
            return;
        }
        let source = field(node, "source")
            .and_then(|s| self.source_string(file, s))
            .map(|spec| self.require(file, &spec));
        let mut handled = false;
        for child in named(node) {
            match child.kind() {
                "export_clause" => {
                    handled = true;
                    for spec in named(child) {
                        let Some(name) = field(spec, "name") else {
                            continue;
                        };
                        let public = field(spec, "alias").unwrap_or(name);
                        let name = self.text(file, name);
                        let value = match &source {
                            Some(module) => self.named_of(module.clone(), name),
                            None => self.lookup(scope, name),
                        };
                        self.export(scope, self.text(file, public), value);
                    }
                }
                "namespace_export" => {
                    handled = true;
                    if let (Some(name), Some(module)) = (named(child).first(), &source) {
                        self.export(scope, self.text(file, *name), module.clone());
                    }
                }
                _ => {}
            }
        }
        if !handled
            && let Some(Value::Obj(id)) = &source
            && let Object::Plain(map) = &self.objects[*id]
        {
            for (name, value) in map.clone() {
                if name != "default" {
                    self.export(scope, &name, value);
                }
            }
        }
    }

    fn hoist(&mut self, file: FileId, statements: &[Node<'a>], scope: ScopeId) {
        for statement in statements {
            let node = match statement.kind() {
                "export_statement" => match field(*statement, "declaration") {
                    Some(d) => d,
                    None => continue,
                },
                _ => *statement,
            };
            let Some(name) = field(node, "name") else {
                continue;
            };
            let func = Func {
                file,
                node,
                scope,
                this: self.scopes[scope].this,
            };
            let value = match node.kind() {
                "function_declaration" | "generator_function_declaration" => Value::Func(func),
                "class_declaration" | "abstract_class_declaration" => Value::Class(func),
                _ => continue,
            };
            let name = self.text(file, name);
            self.declare(scope, name, value);
        }
    }

    /// Counts one unit of work; false once the analysis has done enough.
    fn step(&mut self) -> bool {
        self.steps += 1;
        self.steps < MAX_STEPS && self.objects.len() < MAX_OBJECTS
    }

    /// Executes one statement. `ret` receives the first returned value.
    fn exec(&mut self, file: FileId, node: Node<'a>, scope: ScopeId, ret: &mut Option<Value<'a>>) {
        if self.nesting >= MAX_NESTING || !self.step() {
            return;
        }
        self.nesting += 1;
        self.exec_inner(file, node, scope, ret);
        self.nesting -= 1;
    }

    fn exec_inner(
        &mut self,
        file: FileId,
        node: Node<'a>,
        scope: ScopeId,
        ret: &mut Option<Value<'a>>,
    ) {
        match node.kind() {
            "expression_statement" => {
                for expr in named(node) {
                    self.eval(file, expr, scope);
                }
            }
            "lexical_declaration" | "variable_declaration" => {
                for declarator in named(node) {
                    let Some(pattern) = field(declarator, "name") else {
                        continue;
                    };
                    let value = match field(declarator, "value") {
                        Some(v) => self.eval(file, v, scope),
                        None => Value::Unknown,
                    };
                    self.bind(file, pattern, value, scope);
                }
            }
            "return_statement" => {
                if let Some(expr) = named(node).first() {
                    let value = self.eval(file, *expr, scope);
                    if ret.as_ref().is_none_or(|r| matches!(r, Value::Unknown)) {
                        *ret = Some(value);
                    }
                }
            }
            "export_statement" => self.export_statement(file, node, scope),
            "function_declaration"
            | "generator_function_declaration"
            | "class_declaration"
            | "abstract_class_declaration"
            | "import_statement" => {}
            "statement_block" => {
                let inner = self.new_scope(Some(scope), self.scopes[scope].this);
                let statements = named(node);
                self.hoist(file, &statements, inner);
                for s in statements {
                    self.exec(file, s, inner, ret);
                }
            }
            "if_statement" => {
                if let Some(condition) = field(node, "condition") {
                    self.eval(file, condition, scope);
                }
                for branch in ["consequence", "alternative"] {
                    if let Some(b) = field(node, branch) {
                        self.exec(file, b, scope, ret);
                    }
                }
            }
            "for_in_statement" => {
                let (Some(left), Some(right), Some(body)) = (
                    field(node, "left"),
                    field(node, "right"),
                    field(node, "body"),
                ) else {
                    return;
                };
                // Only a loop over a known array tells us anything.
                if let Value::Array(items) = self.eval(file, right, scope) {
                    for item in items.into_iter().take(100) {
                        let inner = self.new_scope(Some(scope), self.scopes[scope].this);
                        self.bind(file, left, item.value, inner);
                        self.exec(file, body, inner, ret);
                    }
                }
            }
            "else_clause" | "try_statement" | "catch_clause" | "finally_clause"
            | "labeled_statement" | "for_statement" | "while_statement" => {
                for child in named(node) {
                    if child.kind().ends_with("statement")
                        || child.kind().ends_with("clause")
                        || child.kind() == "statement_block"
                    {
                        self.exec(file, child, scope, ret);
                    }
                }
            }
            _ => {}
        }
    }

    fn bind(&mut self, file: FileId, pattern: Node<'a>, value: Value<'a>, scope: ScopeId) {
        self.bind_within(file, pattern, value, scope, 16);
    }

    fn bind_within(
        &mut self,
        file: FileId,
        pattern: Node<'a>,
        value: Value<'a>,
        scope: ScopeId,
        depth: u32,
    ) {
        let Some(depth) = depth.checked_sub(1) else {
            return;
        };
        match pattern.kind() {
            "identifier" | "shorthand_property_identifier_pattern" => {
                self.declare(scope, self.text(file, pattern), value);
            }
            "object_pattern" => {
                for part in named(pattern) {
                    match part.kind() {
                        "shorthand_property_identifier_pattern" => {
                            let name = self.text(file, part);
                            let v = self.property(&value, name);
                            self.declare(scope, name, v);
                        }
                        "pair_pattern" => {
                            if let (Some(key), Some(target)) =
                                (field(part, "key"), field(part, "value"))
                            {
                                let key = self.text(file, key).trim_matches(['"', '\'']);
                                let v = self.property(&value, key);
                                self.bind_within(file, target, v, scope, depth);
                            }
                        }
                        "object_assignment_pattern" => {
                            if let Some(left) = field(part, "left") {
                                let v = self.property(&value, self.text(file, left));
                                self.bind_within(file, left, v, scope, depth);
                            }
                        }
                        _ => {}
                    }
                }
            }
            "array_pattern" => {
                if let Value::Array(items) = value {
                    for (target, item) in named(pattern).into_iter().zip(items) {
                        self.bind_within(file, target, item.value, scope, depth);
                    }
                }
            }
            "assignment_pattern" => {
                if let Some(left) = field(pattern, "left") {
                    let value = match (value, field(pattern, "right")) {
                        (Value::Unknown, Some(right)) => self.eval(file, right, scope),
                        (value, _) => value,
                    };
                    self.bind_within(file, left, value, scope, depth);
                }
            }
            _ => {}
        }
    }

    /// How an argument is called in the source: `auth.required`, `requireRole`.
    pub fn name_of(&self, file: FileId, node: Node<'a>) -> Option<String> {
        self.name_within(file, node, 8)
    }

    fn name_within(&self, file: FileId, node: Node<'a>, depth: u32) -> Option<String> {
        let depth = depth.checked_sub(1)?;
        let node = unwrap_expr(node);
        match node.kind() {
            "identifier" | "member_expression" => {
                let text = self.text(file, node);
                let text = text.strip_prefix("this.").unwrap_or(text);
                Some(text.split_whitespace().collect())
            }
            "call_expression" | "new_expression" => {
                let callee = field(node, "function").or_else(|| field(node, "constructor"))?;
                let name = self.name_within(file, callee, depth)?;
                let args = field(node, "arguments").map(named).unwrap_or_default();
                // `fn.bind(x)` is still `fn`.
                if let Some(bound) = name.strip_suffix(".bind") {
                    return Some(bound.to_owned());
                }
                // A wrapper around one named function is known by the function.
                if let [only] = args.as_slice()
                    && matches!(only.kind(), "identifier" | "member_expression")
                    && name.to_lowercase().contains("async")
                {
                    return self.name_within(file, *only, depth);
                }
                Some(name)
            }
            "function_expression" | "function_declaration" => {
                field(node, "name").map(|n| self.text(file, n).to_owned())
            }
            _ => None,
        }
    }

    /// Arguments or array elements as items. `...list` is spread.
    fn items(&mut self, file: FileId, args: &[Node<'a>], scope: ScopeId) -> Vec<Item<'a>> {
        let mut out: Vec<Item<'a>> = Vec::new();
        let mut size = 0;
        for arg in args {
            if size > MAX_ARRAY {
                break;
            }
            if arg.kind() == "spread_element" {
                if let Some(inner) = named(*arg).first()
                    && let Value::Array(items) = self.eval(file, *inner, scope)
                {
                    for item in items {
                        size += 1 + weight(&item.value).elements;
                        out.push(item);
                        if size > MAX_ARRAY {
                            break;
                        }
                    }
                }
                continue;
            }
            let value = self.eval(file, *arg, scope);
            size += 1 + weight(&value).elements;
            out.push(Item {
                name: self.name_of(file, *arg),
                value,
            });
        }
        out
    }

    /// Arguments of `use` or a route method: Express flattens arrays.
    fn handlers(&mut self, file: FileId, args: &[Node<'a>], scope: ScopeId) -> Vec<Item<'a>> {
        let items = self.items(file, args, scope);
        let mut out = Vec::new();
        flatten_into(items, &mut out);
        out
    }

    /// Static evaluation of one syntax node into a `Value`. Nothing from the analyzed
    /// project is ever executed.
    pub fn eval(&mut self, file: FileId, node: Node<'a>, scope: ScopeId) -> Value<'a> {
        if self.depth >= MAX_DEPTH * 4 || !self.step() {
            return Value::Unknown;
        }
        self.depth += 1;
        let value = self.eval_inner(file, node, scope);
        self.depth -= 1;
        if matches!(&value, Value::Str(s) if s.len() > MAX_STRING) {
            return Value::Unknown;
        }
        // Every copy of a value passes through here, so this bounds what is held.
        let cost = weight(&value);
        self.copied = self
            .copied
            .saturating_add(cost.bytes + cost.elements * size_of::<Item<'_>>());
        if self.copied > MAX_COPIED_BYTES {
            return Value::Unknown;
        }
        value
    }

    fn eval_inner(&mut self, file: FileId, node: Node<'a>, scope: ScopeId) -> Value<'a> {
        let node = unwrap_expr(node);
        match node.kind() {
            "identifier" => self.lookup(scope, self.text(file, node)),
            "this" => self.scopes[scope].this.map_or(Value::Unknown, Value::Obj),
            "string" => self
                .source_string(file, node)
                .map_or(Value::Unknown, Value::Str),
            "template_string" => {
                let mut out = String::new();
                let mut at = node.start_byte() + 1;
                let source = &self.files[file].source;
                for part in named(node) {
                    if part.kind() == "template_substitution" {
                        out.push_str(source.get(at..part.start_byte()).unwrap_or_default());
                        at = part.end_byte();
                        let Some(inner) = named(part).first().copied() else {
                            return Value::Unknown;
                        };
                        match self.eval(file, inner, scope) {
                            Value::Str(s) if out.len() + s.len() <= MAX_STRING => out.push_str(&s),
                            _ => return Value::Unknown,
                        }
                    }
                }
                let end = node.end_byte().saturating_sub(1).max(at);
                out.push_str(source.get(at..end).unwrap_or_default());
                Value::Str(out)
            }
            "array" => {
                let children = named(node);
                array(self.items(file, &children, scope))
            }
            "object" => {
                let mut map = BTreeMap::new();
                for part in named(node) {
                    match part.kind() {
                        "pair" => {
                            if let (Some(k), Some(v)) = (field(part, "key"), field(part, "value")) {
                                let key = self.text(file, k).trim_matches(['"', '\'']).to_owned();
                                let value = self.eval(file, v, scope);
                                map.insert(key, value);
                            }
                        }
                        "shorthand_property_identifier" => {
                            let name = self.text(file, part);
                            map.insert(name.to_owned(), self.lookup(scope, name));
                        }
                        "method_definition" => {
                            if let Some(name) = field(part, "name") {
                                let func = Func {
                                    file,
                                    node: part,
                                    scope,
                                    this: None,
                                };
                                map.insert(self.text(file, name).to_owned(), Value::Func(func));
                            }
                        }
                        "spread_element" => {
                            if let Some(inner) = named(part).first()
                                && let Value::Obj(id) = self.eval(file, *inner, scope)
                                && let Object::Plain(other) = &self.objects[id]
                            {
                                map.extend(other.clone());
                            }
                        }
                        _ => {}
                    }
                }
                Value::Obj(self.add(Object::Plain(map)))
            }
            kind if is_function_kind(kind) => Value::Func(Func {
                file,
                node,
                scope,
                this: self.scopes[scope].this,
            }),
            "class" => Value::Class(Func {
                file,
                node,
                scope,
                this: None,
            }),
            "member_expression" => {
                let (Some(object), Some(property)) =
                    (field(node, "object"), field(node, "property"))
                else {
                    return Value::Unknown;
                };
                let object = self.eval(file, object, scope);
                let name = self.text(file, property);
                match object {
                    Value::Class(class) => self.static_member(class, name),
                    other => self.property(&other, name),
                }
            }
            "subscript_expression" => {
                let (Some(object), Some(index)) = (field(node, "object"), field(node, "index"))
                else {
                    return Value::Unknown;
                };
                let object = self.eval(file, object, scope);
                match self.eval(file, index, scope) {
                    Value::Str(key) => self.property(&object, &key),
                    _ => Value::Unknown,
                }
            }
            "assignment_expression" => {
                let (Some(left), Some(right)) = (field(node, "left"), field(node, "right")) else {
                    return Value::Unknown;
                };
                let value = self.eval(file, right, scope);
                match left.kind() {
                    "identifier" => self.assign(scope, self.text(file, left), value.clone()),
                    "member_expression" => {
                        if let (Some(object), Some(property)) =
                            (field(left, "object"), field(left, "property"))
                        {
                            let object = self.eval(file, object, scope);
                            self.set_property(&object, self.text(file, property), value.clone());
                        }
                    }
                    _ => {}
                }
                value
            }
            "ternary_expression" => {
                let mut result = Value::Unknown;
                for side in ["consequence", "alternative"] {
                    if let Some(n) = field(node, side) {
                        let v = self.eval(file, n, scope);
                        if matches!(result, Value::Unknown) {
                            result = v;
                        }
                    }
                }
                result
            }
            "binary_expression" => {
                let (Some(left), Some(right), Some(op)) = (
                    field(node, "left"),
                    field(node, "right"),
                    field(node, "operator"),
                ) else {
                    return Value::Unknown;
                };
                let left = self.eval(file, left, scope);
                let right = self.eval(file, right, scope);
                match (op.kind(), left, right) {
                    ("+", Value::Str(a), Value::Str(b)) => Value::Str(a + &b),
                    ("||" | "??", Value::Unknown, b) => b,
                    ("||" | "??", a, _) => a,
                    ("&&", _, b) => b,
                    _ => Value::Unknown,
                }
            }
            "sequence_expression" => {
                let mut last = Value::Unknown;
                for part in named(node) {
                    last = self.eval(file, part, scope);
                }
                last
            }
            "call_expression" => self.eval_call(file, node, scope),
            "new_expression" => {
                let Some(constructor) = field(node, "constructor") else {
                    return Value::Unknown;
                };
                let args = field(node, "arguments").map(named).unwrap_or_default();
                let callee = self.eval(file, constructor, scope);
                match callee {
                    Value::Class(class) => {
                        let args = self.items(file, &args, scope);
                        self.construct(class, args)
                    }
                    Value::Package(p) if is_router_factory(&p) => self.new_router(file, false),
                    _ => Value::Unknown,
                }
            }
            _ => Value::Unknown,
        }
    }

    fn new_router(&mut self, file: FileId, is_app: bool) -> Value<'a> {
        Value::Obj(self.add(Object::Router(Router {
            is_app,
            file,
            layers: Vec::new(),
            mounted: false,
        })))
    }

    fn eval_call(&mut self, file: FileId, node: Node<'a>, scope: ScopeId) -> Value<'a> {
        let (Some(callee), Some(arguments)) = (field(node, "function"), field(node, "arguments"))
        else {
            return Value::Unknown;
        };
        if arguments.kind() != "arguments" {
            return Value::Unknown; // tagged template
        }
        let args = named(arguments);
        let callee = unwrap_expr(callee);

        if callee.kind() == "import"
            || (callee.kind() == "identifier" && self.text(file, callee) == "require")
        {
            return match args.first().and_then(|a| self.source_string(file, *a)) {
                Some(spec) => self.require(file, &spec),
                None => Value::Unknown,
            };
        }

        if callee.kind() == "member_expression"
            && let (Some(object), Some(property)) =
                (field(callee, "object"), field(callee, "property"))
        {
            let method = self.text(file, property);
            let object = self.eval(file, object, scope);
            match object {
                Value::Obj(id) if matches!(self.objects[id], Object::Router(_)) => {
                    return self.router_call(file, node, id, method, &args, scope);
                }
                Value::Obj(id) => {
                    if let Object::Route { router, paths } = &self.objects[id] {
                        let (router, paths) = (*router, paths.clone());
                        if METHODS.contains(&method) || method == "all" {
                            let items = self.handlers(file, &args, scope);
                            self.add_route(file, node, router, method, paths, items);
                        }
                        return Value::Obj(id);
                    }
                    let target = self.property(&Value::Obj(id), method);
                    return self.apply(file, target, &args, scope);
                }
                Value::Func(f) if method == "bind" => {
                    let this = args.first().map(|a| self.eval(file, *a, scope));
                    let this = match this {
                        Some(Value::Obj(id)) => Some(id),
                        _ => f.this,
                    };
                    return Value::Func(Func { this, ..f });
                }
                Value::Array(items) if matches!(method, "forEach" | "map") => {
                    let Some(callback) = args.first() else {
                        return Value::Unknown;
                    };
                    let mut results = Vec::new();
                    if let Value::Func(f) = self.eval(file, *callback, scope) {
                        for item in items.into_iter().take(100) {
                            let value = self.invoke(f, vec![item]);
                            results.push(Item { name: None, value });
                        }
                    }
                    return array(results);
                }
                Value::Class(class) => {
                    let target = self.static_member(class, method);
                    return self.apply(file, target, &args, scope);
                }
                Value::Package(p) => {
                    let target = self.property(&Value::Package(p), method);
                    return self.apply(file, target, &args, scope);
                }
                // e.g. `db.connect().then(start)`
                _ => return self.apply(file, Value::Unknown, &args, scope),
            }
        }

        let target = self.eval(file, callee, scope);
        self.apply(file, target, &args, scope)
    }

    fn apply(
        &mut self,
        file: FileId,
        target: Value<'a>,
        args: &[Node<'a>],
        scope: ScopeId,
    ) -> Value<'a> {
        if let Value::Package(p) = &target {
            if p == "express" || p == "express.default" {
                return self.new_router(file, true);
            }
            if is_router_factory(p) {
                return self.new_router(file, false);
            }
        }
        let values = self.items(file, args, scope);
        let handed: Vec<Func<'a>> = values.iter().flat_map(Item::funcs).collect();
        let result = match target {
            Value::Func(f) => self.invoke(f, values),
            Value::Wrapped(fs) => match fs.first() {
                Some(f) => self.invoke(*f, values),
                None => Value::Unknown,
            },
            _ => {
                // Callbacks of code we cannot see may still register routes.
                for f in &handed {
                    if !self.invoked.contains(&key_of(f)) {
                        self.invoke(*f, Vec::new());
                    }
                }
                Value::Unknown
            }
        };
        if handed.is_empty() {
            return result;
        }
        match result {
            Value::Func(f) => {
                Value::Wrapped(std::iter::once(f).chain(handed).take(MAX_WRAPPED).collect())
            }
            Value::Wrapped(mut fs) => {
                fs.extend(handed);
                fs.truncate(MAX_WRAPPED);
                Value::Wrapped(fs)
            }
            Value::Unknown => Value::Wrapped(handed.into_iter().take(MAX_WRAPPED).collect()),
            other => other,
        }
    }

    pub fn invoke(&mut self, func: Func<'a>, args: Vec<Item<'a>>) -> Value<'a> {
        if self.depth >= MAX_DEPTH || self.calls >= MAX_CALLS {
            return Value::Unknown;
        }
        self.calls += 1;
        self.depth += 1;
        self.invoked.insert(key_of(&func));
        let scope = self.new_scope(Some(func.scope), func.this);
        let patterns = param_patterns(func.node);
        for (i, pattern) in patterns.iter().enumerate() {
            let value = args.get(i).map_or(Value::Unknown, |a| a.value.clone());
            self.bind(func.file, *pattern, value, scope);
        }
        let mut ret = None;
        if let Some(body) = field(func.node, "body") {
            if body.kind() == "statement_block" {
                let statements = named(body);
                self.hoist(func.file, &statements, scope);
                for s in statements {
                    self.exec(func.file, s, scope, &mut ret);
                }
            } else {
                ret = Some(self.eval(func.file, body, scope));
            }
        }
        self.depth -= 1;
        ret.unwrap_or(Value::Unknown)
    }

    fn static_member(&mut self, class: Func<'a>, name: &str) -> Value<'a> {
        let Some(body) = field(class.node, "body") else {
            return Value::Unknown;
        };
        for member in named(body) {
            let is_static = member
                .children(&mut member.walk())
                .any(|c| c.kind() == "static");
            let key = field(member, "name").or_else(|| field(member, "property"));
            if is_static && key.is_some_and(|k| self.text(class.file, k) == name) {
                return match member.kind() {
                    "method_definition" => Value::Func(Func {
                        node: member,
                        ..class
                    }),
                    _ => match field(member, "value") {
                        Some(v) => self.eval(class.file, v, class.scope),
                        None => Value::Unknown,
                    },
                };
            }
        }
        Value::Unknown
    }

    fn construct(&mut self, class: Func<'a>, args: Vec<Item<'a>>) -> Value<'a> {
        if self.depth >= MAX_DEPTH || self.calls >= MAX_CALLS {
            return Value::Unknown;
        }
        let Some(body) = field(class.node, "body") else {
            return Value::Unknown;
        };
        let id = self.add(Object::Plain(BTreeMap::new()));
        let this = Value::Obj(id);
        let scope = self.new_scope(Some(class.scope), Some(id));
        let mut constructor = None;
        let members = named(body);
        for member in &members {
            if member.kind() == "method_definition"
                && let Some(name) = field(*member, "name")
            {
                let func = Func {
                    file: class.file,
                    node: *member,
                    scope,
                    this: Some(id),
                };
                match self.text(class.file, name) {
                    "constructor" => constructor = Some(func),
                    name => self.set_property(&this, name, Value::Func(func)),
                }
            }
        }
        for member in &members {
            if matches!(
                member.kind(),
                "field_definition" | "public_field_definition"
            ) && let Some(key) = field(*member, "name").or_else(|| field(*member, "property"))
                && let Some(value) = field(*member, "value")
            {
                let value = self.eval(class.file, value, scope);
                self.set_property(&this, self.text(class.file, key), value);
            }
        }
        if let Some(constructor) = constructor {
            // TS `constructor(private service: Service)` also sets `this.service`.
            if let Some(params) = field(constructor.node, "parameters") {
                for (i, p) in named(params).iter().enumerate() {
                    let is_property = named(*p)
                        .iter()
                        .any(|c| c.kind() == "accessibility_modifier");
                    if is_property
                        && let Some(pattern) = field(*p, "pattern")
                        && let Some(arg) = args.get(i)
                    {
                        let value = arg.value.clone();
                        self.set_property(&this, self.text(class.file, pattern), value);
                    }
                }
            }
            self.invoke(constructor, args);
        }
        this
    }

    fn paths(&self, value: &Value<'a>) -> Option<Vec<String>> {
        match value {
            Value::Str(s) => Some(vec![s.clone()]),
            Value::Array(items) if !items.is_empty() => items
                .iter()
                .map(|i| match &i.value {
                    Value::Str(s) => Some(s.clone()),
                    _ => None,
                })
                .collect(),
            _ => None,
        }
    }

    fn router_call(
        &mut self,
        file: FileId,
        node: Node<'a>,
        router: ObjId,
        method: &str,
        args: &[Node<'a>],
        scope: ScopeId,
    ) -> Value<'a> {
        match method {
            "use" => {
                let Some(first) = args.first() else {
                    return Value::Obj(router);
                };
                let value = self.eval(file, *first, scope);
                let (paths, rest) = match self.paths(&value) {
                    Some(paths) => (paths, &args[1..]),
                    // A path we cannot compute: everything below it is unknown.
                    None if matches!(
                        unwrap_expr(*first).kind(),
                        "string" | "template_string" | "binary_expression" | "regex"
                    ) =>
                    {
                        return Value::Obj(router);
                    }
                    None => (vec!["/".to_owned()], args),
                };
                let items = self.handlers(file, rest, scope);
                for item in &items {
                    if let Value::Obj(child) = item.value
                        && child != router
                        && let Object::Router(r) = &mut self.objects[child]
                    {
                        r.mounted = true;
                    }
                }
                self.push_layer(router, Layer::Use { paths, items, file });
                Value::Obj(router)
            }
            "route" => {
                let Some(paths) = args.first().and_then(|a| {
                    let v = self.eval(file, *a, scope);
                    self.paths(&v)
                }) else {
                    return Value::Unknown;
                };
                Value::Obj(self.add(Object::Route { router, paths }))
            }
            m if (METHODS.contains(&m) || m == "all") && args.len() >= 2 => {
                let value = self.eval(file, args[0], scope);
                if let Some(paths) = self.paths(&value) {
                    let items = self.handlers(file, &args[1..], scope);
                    self.add_route(file, node, router, m, paths, items);
                }
                Value::Obj(router)
            }
            "listen" => Value::Unknown,
            _ => Value::Obj(router),
        }
    }

    fn push_layer(&mut self, router: ObjId, layer: Layer<'a>) {
        self.layers += 1;
        if self.layers <= MAX_LAYERS
            && let Object::Router(r) = &mut self.objects[router]
        {
            r.layers.push(layer);
        }
    }

    fn add_route(
        &mut self,
        file: FileId,
        node: Node<'a>,
        router: ObjId,
        method: &str,
        paths: Vec<String>,
        items: Vec<Item<'a>>,
    ) {
        if items.is_empty() {
            return;
        }
        // For `router.route(p).get(h)` the line of the verb, not of `route`.
        let line = field(node, "function")
            .and_then(|f| field(f, "property"))
            .map_or(node.start_position().row, |p| p.start_position().row)
            as u32
            + 1;
        let methods: Vec<&'static str> = match METHODS.iter().find(|m| **m == method) {
            Some(m) => vec![upper(m)],
            // A catch-all `all('*')` is a fallback handler, not an endpoint.
            None if paths.iter().all(|p| p.contains('*')) => return,
            None => ALL_EXPANDS_TO.to_vec(),
        };
        for method in methods {
            self.push_layer(
                router,
                Layer::Route {
                    method,
                    paths: paths.clone(),
                    items: items.clone(),
                    file,
                    line,
                },
            );
        }
    }

    /// Runs app factories that nothing called statically.
    pub fn run_uncalled_factories(&mut self) {
        let modules: Vec<ObjId> = self.modules.values().copied().collect();
        let mut pending = Vec::new();
        for module in modules {
            let exports = self.property(&Value::Obj(module), "exports");
            let mut values = vec![exports.clone()];
            if let Value::Obj(id) = exports
                && let Object::Plain(map) = &self.objects[id]
            {
                values.extend(map.values().cloned());
            }
            for value in values {
                if let Value::Func(f) = value
                    && !self.invoked.contains(&key_of(&f))
                    && self.text(f.file, f.node).contains("express()")
                {
                    pending.push(f);
                }
            }
        }
        pending.sort_by_key(key_of);
        for f in pending {
            self.invoke(f, Vec::new());
        }
    }
}

fn upper(method: &str) -> &'static str {
    match method {
        "get" => "GET",
        "post" => "POST",
        "put" => "PUT",
        "patch" => "PATCH",
        "delete" => "DELETE",
        "head" => "HEAD",
        _ => "OPTIONS",
    }
}

fn is_router_factory(package: &str) -> bool {
    matches!(
        package,
        "express.Router" | "express.default.Router" | "express-promise-router"
    )
}

/// What a value costs to copy or walk. Cheap, because every array is bounded.
#[derive(Default)]
struct Weight {
    elements: usize,
    depth: usize,
    bytes: usize,
}

fn weight(value: &Value<'_>) -> Weight {
    match value {
        Value::Str(s) | Value::Package(s) => Weight {
            bytes: s.len(),
            ..Weight::default()
        },
        Value::Array(items) => items.iter().fold(
            Weight {
                depth: 1,
                ..Weight::default()
            },
            |total, item| {
                let inner = weight(&item.value);
                Weight {
                    elements: total.elements + 1 + inner.elements,
                    depth: total.depth.max(inner.depth + 1),
                    bytes: total.bytes + inner.bytes + item.name.as_ref().map_or(0, String::len),
                }
            },
        ),
        _ => Weight::default(),
    }
}

/// The only way to make an array value, so copying or walking one stays cheap.
fn array(items: Vec<Item<'_>>) -> Value<'_> {
    let value = Value::Array(items);
    let cost = weight(&value);
    if cost.elements > MAX_ARRAY || cost.depth > MAX_ARRAY_DEPTH || cost.bytes > MAX_ARRAY_BYTES {
        Value::Unknown
    } else {
        value
    }
}

fn flatten_into<'a>(items: Vec<Item<'a>>, out: &mut Vec<Item<'a>>) {
    for item in items {
        match item.value {
            Value::Array(inner) => flatten_into(inner, out),
            _ => out.push(item),
        }
    }
}
