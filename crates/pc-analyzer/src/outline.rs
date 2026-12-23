//! What a module exports, by name, and what of it runs or changes without being named, so
//! that a use of one export does not count everything the file imports. Whatever is not
//! understood is marked so that the whole file counts.

use crate::bindings::{Bindings, Bound, Pick, is_type_only, loaded, member_pick, plain};
use crate::bindings::{pattern_names, required};
use crate::interp::{field, is_function_kind, named, unwrap_expr};
use pc_js::SourceFile;
use std::collections::{HashMap, HashSet};
use tree_sitter::Node;

/// Methods that only read, so what is passed to them is not kept.
const READERS: [&str; 22] = [
    "at",
    "catch",
    "concat",
    "entries",
    "every",
    "filter",
    "finally",
    "find",
    "findIndex",
    "flatMap",
    "forEach",
    "get",
    "has",
    "includes",
    "indexOf",
    "join",
    "keys",
    "map",
    "reduce",
    "some",
    "then",
    "values",
];

/// Syntax nodes looked at per file while following what is stored; past it, everything
/// stored counts as code.
const MAX_STORED: usize = 200_000;
/// Finding a declaration again costs about this many nodes.
const LOOKUP: usize = 100;

pub(crate) type Range = (usize, usize);

pub(crate) enum Provider {
    /// Code of the file itself.
    Code(Range),
    /// A name the file declares or imports.
    Local(String),
    /// Another module's export.
    From(String, Pick),
}

#[derive(Default)]
pub(crate) struct Outline {
    pub names: HashMap<String, Vec<Provider>>,
    /// Modules whose exports are passed on.
    pub stars: Vec<String>,
    /// Something is exported in a way that is not understood.
    pub opaque: bool,
    /// Statements that do something when the module is loaded.
    pub load: Vec<Range>,
    /// Modules loaded along with this one, so that what they do at load happens too.
    pub imports: Vec<String>,
    /// Statements with a function that registers this file's code into another module.
    pub registers: Vec<Range>,
    /// Written with `import` or `export`.
    pub esm: bool,
    /// `module.exports` is given a value other than an object written there.
    assigned: bool,
    /// For each top-level variable, the statements that may put code into it.
    pub writers: HashMap<String, Vec<Range>>,
}

fn range(node: Node<'_>) -> Range {
    (node.start_byte(), node.end_byte())
}

/// A definition: nothing happens until it is called.
fn is_definition(node: Node<'_>) -> bool {
    is_function_kind(node.kind())
        || matches!(node.kind(), "class" | "class_declaration")
        || node.kind() == "abstract_class_declaration"
}

/// Whether running this statement does something: a call, a `new`, an assignment.
fn has_effect(file: &SourceFile, statement: Node<'_>) -> bool {
    let mut stack = vec![statement];
    while let Some(node) = stack.pop() {
        if matches!(
            node.kind(),
            "call_expression"
                | "new_expression"
                | "assignment_expression"
                | "augmented_assignment_expression"
                | "update_expression"
                | "await_expression"
                | "decorator"
        ) && required(file, node).is_none()
        {
            return true;
        }
        // A function's body does not run here.
        if !is_function_kind(node.kind()) {
            stack.extend(named(node));
        }
    }
    false
}

/// The value of `exports.name = value`, `module.exports = value` and chains of them.
fn exported_value<'t>(file: &SourceFile, statement: Node<'t>) -> Option<Node<'t>> {
    if statement.kind() != "expression_statement" {
        return None;
    }
    let mut value = *named(statement).first()?;
    let mut found = None;
    while value.kind() == "assignment_expression" {
        let mut target = field(value, "left")?;
        while file.text(target) != "exports" && file.text(target) != "module.exports" {
            target = field(target, "object")?;
        }
        value = field(value, "right")?;
        found = Some(value);
    }
    found
}

impl Outline {
    fn provide(&mut self, name: String, provider: Provider) {
        self.names.entry(name).or_default().push(provider);
    }

    /// The value of `module.exports = value` or `export = value`.
    fn single(&mut self, file: &SourceFile, value: Node<'_>) {
        let value = unwrap_expr(value);
        self.assigned |= value.kind() != "object";
        if let Some(spec) = required(file, value) {
            self.stars.push(spec);
        } else if value.kind() == "identifier" {
            let name = file.text(value).to_owned();
            self.provide("default".to_owned(), Provider::Local(name));
        } else if value.kind() == "object" {
            for part in named(value) {
                self.property(file, part);
            }
        } else {
            self.provide("default".to_owned(), Provider::Code(range(value)));
        }
    }

    /// One property of `module.exports = { .. }`.
    fn property(&mut self, file: &SourceFile, part: Node<'_>) {
        match part.kind() {
            "shorthand_property_identifier" => {
                let name = file.text(part).to_owned();
                self.provide(name.clone(), Provider::Local(name));
            }
            "pair" => {
                let (Some(key), Some(value)) = (field(part, "key"), field(part, "value")) else {
                    return;
                };
                if key.kind() == "computed_property_name" {
                    self.opaque = true;
                    return;
                }
                let value = unwrap_expr(value);
                let provider = if value.kind() == "identifier" {
                    Provider::Local(file.text(value).to_owned())
                } else {
                    Provider::Code(range(value))
                };
                self.provide(plain(file, key), provider);
            }
            "method_definition" => {
                if let Some(name) = field(part, "name") {
                    self.provide(plain(file, name), Provider::Code(range(part)));
                }
            }
            "comment" => {}
            _ => self.opaque = true,
        }
    }

    fn export(&mut self, file: &SourceFile, statement: Node<'_>) {
        if is_type_only(statement) {
            return;
        }
        let source = field(statement, "source").and_then(|s| pc_js::string_value(file, s));
        let children: Vec<_> = statement.children(&mut statement.walk()).collect();
        let is_default = children.iter().any(|c| c.kind() == "default");
        let clause = children.iter().find(|c| c.kind() == "export_clause");
        let namespace = children.iter().find(|c| c.kind() == "namespace_export");
        if let Some(clause) = clause {
            for one in named(*clause) {
                let Some(name) = field(one, "name").filter(|_| !is_type_only(one)) else {
                    continue;
                };
                let name = plain(file, name);
                let as_name = field(one, "alias").map_or_else(|| name.clone(), |a| plain(file, a));
                let provider = match &source {
                    Some(spec) => Provider::From(spec.clone(), member_pick(name)),
                    None => Provider::Local(name),
                };
                self.provide(as_name, provider);
            }
        } else if let Some(spec) = source {
            match namespace.and_then(|n| named(*n).first().copied()) {
                Some(name) => {
                    let provider = Provider::From(spec, Pick::Namespace);
                    self.provide(plain(file, name), provider);
                }
                None => self.stars.push(spec),
            }
        } else if let Some(declaration) = field(statement, "declaration") {
            self.declaration(file, statement, declaration, is_default);
        } else if let Some(value) = field(statement, "value") {
            if value.kind() == "identifier" {
                let name = file.text(value).to_owned();
                self.provide("default".to_owned(), Provider::Local(name));
            } else {
                self.provide("default".to_owned(), Provider::Code(range(value)));
            }
        } else if children.iter().any(|c| c.kind() == "=") {
            if let Some(value) = named(statement).last() {
                self.single(file, *value);
            }
        } else if !children.iter().any(|c| c.kind() == "namespace") {
            self.opaque = true;
        }
    }

    fn declaration(
        &mut self,
        file: &SourceFile,
        statement: Node<'_>,
        declaration: Node<'_>,
        is_default: bool,
    ) {
        match declaration.kind() {
            "lexical_declaration" | "variable_declaration" => {
                for one in named(declaration) {
                    let Some(pattern) = field(one, "name") else {
                        continue;
                    };
                    for name in pattern_names(pattern) {
                        let name = file.text(name).to_owned();
                        // Through the bindings, so that later assignments come along.
                        self.provide(name.clone(), Provider::Local(name));
                    }
                }
            }
            "function_declaration"
            | "generator_function_declaration"
            | "class_declaration"
            | "abstract_class_declaration"
            | "enum_declaration"
            | "internal_module" => {
                // The whole statement, so that decorators are part of it.
                if let Some(name) = field(declaration, "name") {
                    self.provide(plain(file, name), Provider::Code(range(statement)));
                }
                if is_default {
                    self.provide("default".to_owned(), Provider::Code(range(statement)));
                }
            }
            "interface_declaration"
            | "type_alias_declaration"
            | "ambient_declaration"
            | "function_signature" => {}
            _ => self.opaque = true,
        }
    }

    /// Looks for every use of `exports`, `module` and a top-level `this`: CommonJS can
    /// export from anywhere, and only the plain forms are understood.
    fn commonjs(&mut self, file: &SourceFile, nodes: &[Node<'_>]) {
        for node in nodes {
            match node.kind() {
                "this" if outside_functions(*node) => self.opaque = true,
                "identifier" | "shorthand_property_identifier" => match file.text(*node) {
                    "exports" => self.exports_use(file, *node),
                    "module" => match node.parent() {
                        Some(p) if p.kind() == "member_expression" => {
                            if field(p, "property").is_some_and(|n| file.text(n) == "exports") {
                                self.exports_use(file, p);
                            }
                        }
                        // `require.main === module`
                        Some(p) if p.kind() == "binary_expression" => {}
                        _ => self.opaque = true,
                    },
                    _ => {}
                },
                _ => {}
            }
        }
    }

    /// `target` is `exports` or `module.exports`.
    fn exports_use(&mut self, file: &SourceFile, target: Node<'_>) {
        let Some(parent) = target.parent() else {
            return;
        };
        let is_left = |node: Node<'_>, of: Node<'_>| {
            of.kind() == "assignment_expression" && field(of, "left") == Some(node)
        };
        // `exports = module.exports = value`
        if is_left(target, parent) {
            let mut value = field(parent, "right");
            while let Some(v) = value.filter(|v| v.kind() == "assignment_expression") {
                value = field(v, "right");
            }
            match value {
                Some(value) if at_top_level(parent) => self.single(file, value),
                _ => self.opaque = true,
            }
            return;
        }
        // The right side of such a chain.
        if parent.kind() == "assignment_expression" && at_top_level(parent) {
            return;
        }
        if parent.kind() != "member_expression" || field(parent, "object") != Some(target) {
            self.opaque = true;
            return;
        }
        let mut chain = parent;
        while let Some(outer) = chain.parent().filter(|p| {
            matches!(p.kind(), "member_expression" | "subscript_expression")
                && field(*p, "object") == Some(chain)
        }) {
            chain = outer;
        }
        let Some(assignment) = chain.parent().filter(|p| is_left(chain, *p)) else {
            // Reading one export: followed where it happens.
            return;
        };
        if chain != parent {
            match field(parent, "property") {
                Some(name) if at_top_level(assignment) => {
                    let name = file.text(name).to_owned();
                    self.provide(name, Provider::Code(range(assignment)));
                }
                _ => self.opaque = true,
            }
            return;
        }
        let name = field(parent, "property").map(|p| file.text(p).to_owned());
        match (name, field(assignment, "right")) {
            (Some(name), Some(value)) if at_top_level(assignment) => {
                let value = unwrap_expr(value);
                let provider = if value.kind() == "identifier" {
                    Provider::Local(file.text(value).to_owned())
                } else {
                    Provider::Code(range(value))
                };
                self.provide(name, provider);
            }
            _ => self.opaque = true,
        }
    }
}

/// Directly a statement of the file, not inside anything.
fn at_top_level(mut node: Node<'_>) -> bool {
    while let Some(parent) = node.parent() {
        match parent.kind() {
            "program" => return true,
            "expression_statement" | "assignment_expression" => node = parent,
            "variable_declarator" | "lexical_declaration" | "variable_declaration" => node = parent,
            _ => return false,
        }
    }
    true
}

/// A `this` that is not the object of a method or class around it.
fn outside_functions(mut node: Node<'_>) -> bool {
    let mut in_function = false;
    while let Some(parent) = node.parent() {
        match parent.kind() {
            "class_body" | "object" => return false,
            kind if is_function_kind(kind) && kind != "arrow_function" => in_function = true,
            // `exports.f = function () { this.g() }` is called on the exports.
            "assignment_expression" if in_function => {
                return field(parent, "left").is_some_and(|l| {
                    let mut root = l;
                    while let Some(object) = field(root, "object") {
                        root = object;
                    }
                    l != root
                });
            }
            "export_statement" if in_function => return true,
            _ => {}
        }
        node = parent;
    }
    // A plain function's `this` is whatever it is called on; only the file's own is exports.
    !in_function
}

/// Takes `cost` from the budget, or says that it is used up.
fn spend(budget: &mut usize, cost: usize) -> bool {
    let left = budget.checked_sub(cost);
    *budget = left.unwrap_or(0);
    left.is_some()
}

/// Whether a value brings code of this file's imports, or a function, with it.
fn carries_code(
    file: &SourceFile,
    bindings: &Bindings,
    value: Node<'_>,
    depth: u8,
    budget: &mut usize,
) -> bool {
    let mut stack = vec![value];
    while let Some(node) = stack.pop() {
        if !spend(budget, 1) {
            return true;
        }
        if is_definition(node) || required(file, node).is_some() {
            return true;
        }
        if matches!(node.kind(), "identifier" | "shorthand_property_identifier") {
            let at = node.start_byte();
            let declared = bindings.get(file.text(node)).map_or(&[][..], Vec::as_slice);
            if !spend(budget, declared.len()) {
                return true;
            }
            for ((from, to), bound) in declared {
                if !(*from..*to).contains(&at) {
                    continue;
                }
                let found = match bound {
                    Bound::Import(..) => true,
                    Bound::Declaration(start, end) => {
                        if !spend(budget, LOOKUP) {
                            return true;
                        }
                        depth > 0
                            && !(*start..*end).contains(&at)
                            && file
                                .root()
                                .descendant_for_byte_range(*start, *end)
                                .is_some_and(|d| carries_code(file, bindings, d, depth - 1, budget))
                    }
                };
                if found {
                    return true;
                }
            }
        }
        stack.extend(named(node));
    }
    false
}

fn root_name<'a>(file: &'a SourceFile, node: Node<'_>) -> &'a str {
    let mut node = unwrap_expr(node);
    while let Some(object) = field(node, "object") {
        node = unwrap_expr(object);
    }
    file.text(node)
}

/// Notes what `statement` may put into one of the file's own variables.
fn writes(
    file: &SourceFile,
    bindings: &Bindings,
    statement: Node<'_>,
    variables: &HashSet<String>,
    found: &mut HashMap<String, Vec<Range>>,
    budget: &mut usize,
) {
    let mut note = |name: &str| {
        let list = found.entry(name.to_owned()).or_default();
        // Statements come in order, so a repeat is the last one.
        if list.last() != Some(&range(statement)) {
            list.push(range(statement));
        }
    };
    let mut carries = |value: Node<'_>| carries_code(file, bindings, value, 2, budget);
    pc_js::walk(statement, &mut |node| match node.kind() {
        "assignment_expression" => {
            let (Some(left), Some(right)) = (field(node, "left"), field(node, "right")) else {
                return;
            };
            let written = if matches!(left.kind(), "object_pattern" | "array_pattern") {
                pattern_names(left)
                    .into_iter()
                    .map(|n| file.text(n))
                    .collect()
            } else {
                vec![root_name(file, left)]
            };
            for name in written {
                if variables.contains(name) && carries(right) {
                    note(name);
                }
            }
        }
        "call_expression" => {
            let (Some(callee), Some(arguments)) =
                (field(node, "function"), field(node, "arguments"))
            else {
                return;
            };
            let reads = field(callee, "property").is_some_and(|p| READERS.contains(&file.text(p)));
            let on = field(callee, "object").map(|o| root_name(file, o));
            if let Some(name) = on.filter(|n| !reads && variables.contains(*n))
                && carries(arguments)
            {
                note(name);
            }
            // `register(table, handler)`
            let passed = named(arguments);
            for one in &passed {
                let name = file.text(*one);
                if one.kind() == "identifier"
                    && variables.contains(name)
                    && passed.iter().any(|other| other != one && carries(*other))
                {
                    note(name);
                }
            }
        }
        _ => {}
    });
}

/// What the file declares at its top that could be given something to keep.
fn variables(file: &SourceFile, statements: &[Node<'_>]) -> HashSet<String> {
    let mut names = HashSet::new();
    for statement in statements {
        let declaration = field(*statement, "declaration").unwrap_or(*statement);
        match declaration.kind() {
            "lexical_declaration" | "variable_declaration" => {
                for one in named(declaration) {
                    let value = field(one, "value");
                    let skip = value.is_some_and(|v| loaded(file, v).is_some());
                    if let Some(pattern) = field(one, "name").filter(|_| !skip) {
                        let bound = pattern_names(pattern).into_iter();
                        names.extend(bound.map(|n| file.text(n).to_owned()));
                    }
                }
            }
            "function_declaration" | "class_declaration" => {
                if let Some(name) = field(declaration, "name") {
                    names.insert(file.text(name).to_owned());
                }
            }
            _ => {}
        }
    }
    names
}

/// Method names that hand something over to be kept.
fn registering(name: &str) -> bool {
    matches!(
        name,
        "use"
            | "on"
            | "once"
            | "hook"
            | "define"
            | "provide"
            | "extend"
            | "mixin"
            | "plugin"
            | "decorate"
            | "handle"
            | "intercept"
            | "subscribe"
    ) || [
        "register",
        "add",
        "set",
        "serialize",
        "deserialize",
        "before",
        "after",
    ]
    .iter()
    .any(|p| name.starts_with(p))
}

/// Whether something in `statement` gives this file's code to another module.
fn registers(
    file: &SourceFile,
    bindings: &Bindings,
    statement: Node<'_>,
    imported: &HashSet<&str>,
    budget: &mut usize,
) -> bool {
    let mut stack = vec![statement];
    while let Some(node) = stack.pop() {
        stack.extend(named(node));
        if node.kind() != "call_expression" {
            continue;
        }
        let (Some(callee), Some(arguments)) = (field(node, "function"), field(node, "arguments"))
        else {
            continue;
        };
        let method = field(callee, "property").unwrap_or(callee);
        if registering(file.text(method))
            && imported.contains(root_name(file, callee))
            && carries_code(file, bindings, arguments, 2, budget)
        {
            return true;
        }
    }
    false
}

/// The modules loaded as soon as `statement` runs, which is when the file is.
fn loads(file: &SourceFile, statement: Node<'_>, found: &mut Vec<String>) {
    if matches!(statement.kind(), "import_statement" | "export_statement") {
        if is_type_only(statement) {
            return;
        }
        let source = field(statement, "source").or_else(|| {
            named(statement)
                .into_iter()
                .find(|c| c.kind() == "import_require_clause")
                .and_then(|c| named(c).last().copied())
        });
        if let Some(spec) = source.and_then(|s| pc_js::string_value(file, s)) {
            found.push(spec);
            return;
        }
    }
    let mut stack = vec![statement];
    while let Some(node) = stack.pop() {
        if let Some(spec) = required(file, node) {
            found.push(spec);
        }
        // What a function loads, it loads when it is called.
        if !is_function_kind(node.kind()) {
            stack.extend(named(node));
        }
    }
}

pub(crate) fn outline(file: &SourceFile, bindings: &Bindings, nodes: &[Node<'_>]) -> Outline {
    let mut outline = Outline::default();
    let mut budget = MAX_STORED;
    let statements = named(file.root());
    let variables = variables(file, &statements);
    let imported: HashSet<&str> = bindings
        .iter()
        .filter(|(_, list)| list.iter().any(|(_, b)| matches!(b, Bound::Import(..))))
        .map(|(name, _)| name.as_str())
        .collect();
    for statement in &statements {
        loads(file, *statement, &mut outline.imports);
        outline.esm |= matches!(statement.kind(), "import_statement" | "export_statement");
        match statement.kind() {
            "import_statement" => continue,
            "export_statement" => outline.export(file, *statement),
            _ => {}
        }
        if registers(file, bindings, *statement, &imported, &mut budget) {
            outline.registers.push(range(*statement));
        }
        // Assigning an export does nothing by itself; working out its value may.
        if has_effect(file, exported_value(file, *statement).unwrap_or(*statement)) {
            outline.load.push(range(*statement));
        }
        let writers = &mut outline.writers;
        writes(file, bindings, *statement, &variables, writers, &mut budget);
    }
    outline.commonjs(file, nodes);
    // What is assigned as a whole replaces, or is replaced by, what is added by name.
    outline.opaque |= outline.assigned && outline.names.keys().any(|n| n != "default");
    outline
}
