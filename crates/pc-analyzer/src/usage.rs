//! What one endpoint uses, as opposed to what the app loads in order to start: the code
//! reached from its handler and from the middleware in front of it. Imports that only other
//! routes use do not count.

use crate::analysis::Analysis;
use crate::interp::{field, is_function_kind, named, unwrap_expr};
use crate::routes::{Route, Span};
use pc_js::{Import, SourceFile};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;
use tree_sitter::Node;

/// Syntax nodes and declarations that may be looked at before giving up and counting
/// everything.
const MAX_VISITS: usize = 5_000_000;
const NO_HANDLER: &str = "its handler could not be followed";
const HIDDEN_LOAD: &str = "it loads modules by a name that cannot be read from the source";
const TOO_LARGE: &str = "the code is too large to follow";

#[derive(Default)]
pub(crate) struct Usage {
    /// Files used, those only partly (where the route is registered) among them.
    pub files: BTreeSet<String>,
    /// Files whose every import counts.
    pub whole: BTreeSet<String>,
    pub packages: BTreeSet<String>,
    pub builtins: BTreeSet<String>,
    pub env: BTreeSet<String>,
    /// String literals in the parts that are used of files not used whole.
    pub strings: BTreeSet<String>,
    /// Why this could not be told apart, so that everything counts as used.
    pub unknown: Option<&'static str>,
}

enum Bound {
    Import(String),
    Declaration(usize, usize),
}

/// A name a file declares, and the part of the file that sees it.
type Bindings = HashMap<String, Vec<((usize, usize), Bound)>>;

enum Work {
    /// Part of a file. In a registration, a reference to a file that holds one of the
    /// route's functions is left to that function, not taken as the whole file.
    Part(Span, bool),
    File(String),
}

struct Walker<'a> {
    root: &'a Path,
    analysis: &'a Analysis,
    function_files: BTreeSet<usize>,
    bindings: HashMap<usize, Bindings>,
    queue: Vec<Work>,
    /// What has been queued, so that nothing is held twice.
    seen: HashSet<(Span, bool)>,
    queued: HashSet<String>,
    opened: BTreeSet<usize>,
    visits: usize,
    usage: Usage,
}

/// The `spec` of `require('spec')` or `import('spec')`, also behind `await` or `.member`.
fn loaded(file: &SourceFile, node: Node<'_>) -> Option<String> {
    let mut node = unwrap_expr(node);
    while node.kind() == "member_expression" {
        node = unwrap_expr(field(node, "object")?);
    }
    if node.kind() != "call_expression" {
        return None;
    }
    let callee = field(node, "function")?;
    if callee.kind() != "import" && file.text(callee) != "require" {
        return None;
    }
    let arg = field(node, "arguments").and_then(|a| named(a).first().copied())?;
    pc_js::string_value(file, arg)
}

fn bindings(file: &SourceFile) -> Bindings {
    let mut found = Bindings::new();
    let program = file.root();
    let mut stack = vec![(program, (program.start_byte(), program.end_byte()))];
    while let Some((node, scope)) = stack.pop() {
        let mut add = |name: Node<'_>, bound: Bound| {
            let list = found.entry(file.text(name).to_owned()).or_default();
            list.push((scope, bound));
        };
        let here = || Bound::Declaration(node.start_byte(), node.end_byte());
        match node.kind() {
            "import_statement" => {
                let mut names = Vec::new();
                pc_js::walk(node, &mut |n| {
                    // `a as b` binds `b`.
                    let renamed = n.parent().is_some_and(|p| {
                        p.kind() == "import_specifier"
                            && field(p, "alias").is_some()
                            && field(p, "alias") != Some(n)
                    });
                    if n.kind() == "identifier" && !renamed {
                        names.push(n);
                    }
                });
                let clause = named(node)
                    .into_iter()
                    .find(|c| c.kind() == "import_require_clause");
                let source =
                    field(node, "source").or_else(|| clause.and_then(|c| named(c).last().copied()));
                if let Some(spec) = source.and_then(|s| pc_js::string_value(file, s)) {
                    for name in names {
                        add(name, Bound::Import(spec.clone()));
                    }
                }
            }
            "variable_declarator" => {
                if let Some(pattern) = field(node, "name") {
                    let spec = field(node, "value").and_then(|v| loaded(file, v));
                    pc_js::walk(pattern, &mut |n| {
                        if matches!(
                            n.kind(),
                            "identifier" | "shorthand_property_identifier_pattern"
                        ) {
                            add(n, spec.clone().map_or_else(here, Bound::Import));
                        }
                    });
                }
            }
            "function_declaration"
            | "generator_function_declaration"
            | "class_declaration"
            | "abstract_class_declaration" => {
                if let Some(name) = field(node, "name") {
                    add(name, here());
                }
            }
            "assignment_expression" => {
                if let Some(left) = field(node, "left").filter(|l| l.kind() == "identifier") {
                    add(left, here());
                }
            }
            _ => {}
        }
        let inner = if is_function_kind(node.kind()) {
            (node.start_byte(), node.end_byte())
        } else {
            scope
        };
        for child in node.named_children(&mut node.walk()) {
            stack.push((child, inner));
        }
    }
    found
}

impl Walker<'_> {
    fn import(&mut self, file: usize, spec: &str, registration: bool) {
        let path = &self.analysis.paths[file];
        match self.analysis.aliases.resolve(self.root, path, spec) {
            Import::File(target) => {
                let holds_a_function = self
                    .analysis
                    .id_of(&target)
                    .is_some_and(|id| self.function_files.contains(&id));
                if !(registration && holds_a_function) {
                    self.queue_file(target);
                }
            }
            Import::Package(name) => {
                self.usage.packages.insert(name);
            }
            Import::Builtin(name) => {
                self.usage.builtins.insert(name);
            }
            Import::Missing(_) => {}
        }
    }

    fn queue_file(&mut self, path: String) {
        if self.queued.insert(path.clone()) {
            self.queue.push(Work::File(path));
        }
    }

    fn queue_part(&mut self, span: Span, registration: bool) {
        if self.seen.insert((span, registration)) {
            self.queue.push(Work::Part(span, registration));
        }
    }

    /// Counts work done. Once there has been too much, everything counts as used.
    fn charge(&mut self, work: usize) -> bool {
        self.visits = self.visits.saturating_add(work);
        if self.visits <= MAX_VISITS {
            return true;
        }
        self.usage.unknown = Some(TOO_LARGE);
        false
    }

    /// Marks a file as used in part. What it imports only for effect runs either way.
    fn open(&mut self, file: usize) {
        self.usage.files.insert(self.analysis.paths[file].clone());
        if !self.opened.insert(file) {
            return;
        }
        let analysis = self.analysis;
        let source = &analysis.files[file];
        for statement in named(source.root()) {
            let spec = match statement.kind() {
                "import_statement" if statement.named_child_count() == 1 => {
                    field(statement, "source").and_then(|s| pc_js::string_value(source, s))
                }
                "expression_statement" => named(statement).first().and_then(|e| loaded(source, *e)),
                _ => None,
            };
            if let Some(spec) = spec {
                self.import(file, &spec, false);
            }
        }
    }

    fn part(&mut self, (file, start, end): Span, registration: bool) {
        let analysis = self.analysis;
        let source = &analysis.files[file];
        let Some(node) = source.root().descendant_for_byte_range(start, end) else {
            return;
        };
        self.open(file);
        let mut nodes = Vec::new();
        pc_js::walk(node, &mut |n| nodes.push(n));
        if !self.charge(nodes.len()) {
            return;
        }
        self.bindings
            .entry(file)
            .or_insert_with(|| bindings(source));
        // Loads already followed from here.
        let mut loads: HashSet<String> = HashSet::new();
        for node in nodes {
            if self.visits > MAX_VISITS {
                return;
            }
            match node.kind() {
                "identifier" | "shorthand_property_identifier" => {
                    let at = node.start_byte();
                    let name = source.text(node);
                    let declared = self.bindings[&file].get(name).map_or(0, Vec::len);
                    if !self.charge(declared) {
                        return;
                    }
                    let found: Vec<(Option<String>, usize, usize)> = self.bindings[&file]
                        .get(name)
                        .into_iter()
                        .flatten()
                        .filter(|((from, to), _)| (*from..*to).contains(&at))
                        .map(|(_, bound)| match bound {
                            Bound::Import(spec) => (Some(spec.clone()), 0, 0),
                            Bound::Declaration(from, to) => (None, *from, *to),
                        })
                        .collect();
                    for (spec, from, to) in found {
                        match spec {
                            Some(spec) => {
                                if loads.insert(spec.clone()) {
                                    self.import(file, &spec, registration);
                                }
                            }
                            // Not the declaration being read.
                            None if (from, to) != (start, end) => {
                                self.queue_part((file, from, to), registration);
                            }
                            None => {}
                        }
                    }
                }
                "call_expression" => {
                    if let Some(spec) = loaded(source, node)
                        && loads.insert(spec.clone())
                    {
                        self.import(file, &spec, registration);
                    }
                }
                "member_expression" | "subscript_expression" => {
                    let from_env =
                        field(node, "object").is_some_and(|o| source.text(o) == "process.env");
                    let name = match field(node, "property") {
                        Some(p) => Some(source.text(p).to_owned()),
                        None => field(node, "index").and_then(|i| pc_js::string_value(source, i)),
                    };
                    if let Some(name) = name.filter(|_| from_env) {
                        self.usage.env.insert(name);
                    }
                }
                "string" | "template_string" => {
                    self.usage.strings.insert(source.text(node).to_owned());
                }
                _ => {}
            }
        }
    }

    fn whole(&mut self, path: String) {
        let analysis = self.analysis;
        let id = analysis.id_of(&path);
        // A file that registers routes holds every route's imports: it is opened part by
        // part, and what it exports is not followed further.
        if let Some(id) = id.filter(|id| analysis.registrars.contains(id)) {
            self.open(id);
            return;
        }
        self.usage.files.insert(path.clone());
        if !self.usage.whole.insert(path) {
            return;
        }
        let Some(facts) = id.map(|id| &analysis.facts[id]) else {
            return;
        };
        for file in &facts.files {
            self.queue_file(file.clone());
        }
        self.usage.packages.extend(facts.packages.iter().cloned());
        self.usage.builtins.extend(facts.builtins.iter().cloned());
        self.usage.env.extend(facts.env.keys().cloned());
        if facts.dynamic_require || facts.aliased_import {
            self.usage.unknown = Some(HIDDEN_LOAD);
        }
    }

    fn drain(&mut self) {
        while let Some(work) = self.queue.pop() {
            if self.visits > MAX_VISITS {
                self.queue.clear();
                return;
            }
            match work {
                Work::Part(span, registration) => self.part(span, registration),
                Work::File(path) => self.whole(path),
            }
        }
    }
}

pub(crate) fn usage(root: &Path, analysis: &Analysis, route: &Route) -> Usage {
    let mut walker = Walker {
        root,
        analysis,
        function_files: route.functions.iter().map(|f| f.0).collect(),
        bindings: HashMap::new(),
        queue: Vec::new(),
        seen: HashSet::new(),
        queued: HashSet::new(),
        opened: BTreeSet::new(),
        visits: 0,
        usage: Usage::default(),
    };

    for file in &route.chain_files {
        walker.open(*file);
    }
    // The handler before the rest, to see whether anything is known about it.
    if !route.handler_resolved {
        let before = (walker.queue.len(), walker.usage.packages.len());
        if let Some(span) = route.handler {
            walker.part(span, true);
        }
        if before == (walker.queue.len(), walker.usage.packages.len()) {
            walker.usage.unknown = Some(NO_HANDLER);
        }
    }
    for span in &route.functions {
        walker.queue_part(*span, false);
    }
    for span in &route.registrations {
        walker.queue_part(*span, true);
    }
    walker.drain();
    // Whatever the route does, the framework serves it.
    walker.usage.packages.insert("express".to_owned());
    walker.usage
}
