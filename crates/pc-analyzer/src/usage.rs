//! What one endpoint uses, as opposed to what the app loads in order to start: the code
//! reached from its handler and from the middleware in front of it. Imports that only other
//! routes or functions use do not count. Where that cannot be told, the whole file does.

use crate::analysis::Analysis;
use crate::bindings::{Bindings, Bound, Pick, bindings, loaded, member_pick, required};
use crate::deps::{FileAccess, file_access, is_specifier, read_file};
use crate::interp::{field, named};
use crate::outline::{Outline, Provider, outline};
use crate::routes::{Route, Span};
use pc_js::{Import, SourceFile};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;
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
    /// Those that may name a file the endpoint reads: not what only loading runs.
    pub names: BTreeSet<String>,
    /// Files that code which is used reads, not what only loading runs.
    pub reads: BTreeSet<String>,
    /// Why this could not be told apart, so that everything counts as used.
    pub unknown: Option<&'static str>,
    /// Code that is used reads files by names only known when it runs.
    pub builds_paths: bool,
    /// Code that is used renders a view.
    pub renders: bool,
    /// Any file the app reads may be one of them.
    pub any_asset: bool,
    /// Followed by name, so what it says is used is meant to be sure.
    pub exact: bool,
}

enum Work {
    /// Part of a file. In a registration, a reference to a file that holds one of the
    /// route's functions is left to that function, not taken as the whole file.
    Part(Span, bool),
    /// A statement that runs because its module loads. What it writes does not say which
    /// files the endpoint reads, unless the endpoint also refers to it.
    AtLoad(Span),
    File(String),
    /// What one export of a file needs.
    Export(String, String),
    /// What happens because a file is loaded.
    Load(usize),
}

struct Walker<'a> {
    /// Follow imports by the name that is used. Without this every file that is reached
    /// counts whole: less exact, but it misses less.
    by_name: bool,
    root: &'a Path,
    analysis: &'a Analysis,
    function_files: BTreeSet<usize>,
    /// The part being walked is one that only loading runs.
    loading: bool,
    bindings: HashMap<usize, Rc<Bindings>>,
    outlines: HashMap<usize, Rc<Outline>>,
    queue: Vec<Work>,
    /// What has been queued, so that nothing is held twice.
    seen: HashSet<(Span, bool)>,
    queued: HashSet<String>,
    exported: HashSet<(String, String)>,
    opened: BTreeSet<usize>,
    /// Files whose loading has been followed.
    ran: HashSet<usize>,
    visits: usize,
    usage: Usage,
}

/// Wrappers that do not change what is read off a value.
fn wrapped(mut node: Node<'_>) -> Node<'_> {
    while let Some(parent) = node.parent().filter(|p| {
        matches!(
            p.kind(),
            "parenthesized_expression"
                | "await_expression"
                | "non_null_expression"
                | "as_expression"
                | "satisfies_expression"
                | "type_assertion"
                | "instantiation_expression"
        )
    }) {
        node = parent;
    }
    node
}

/// Which member is read off the module at `node`; all of it if that cannot be told.
fn read_off(source: &SourceFile, node: Node<'_>) -> Pick {
    let node = wrapped(node);
    let Some(parent) = node.parent() else {
        return Pick::Namespace;
    };
    if field(parent, "object") != Some(node) {
        return Pick::Namespace;
    }
    let name = match parent.kind() {
        "member_expression" => field(parent, "property").map(|p| source.text(p).to_owned()),
        "subscript_expression" => {
            field(parent, "index").and_then(|i| pc_js::string_value(source, i))
        }
        _ => None,
    };
    name.map_or(Pick::Namespace, member_pick)
}

/// Where the name is being bound, not used.
fn is_binding_site(mut node: Node<'_>) -> bool {
    while let Some(parent) = node.parent() {
        match parent.kind() {
            "variable_declarator" => return field(parent, "name") == Some(node),
            "object_pattern" | "array_pattern" | "pair_pattern" | "rest_pattern" => node = parent,
            "object_assignment_pattern" if field(parent, "left") == Some(node) => node = parent,
            _ => return false,
        }
    }
    false
}

/// `typeof x` and `x.Type` are gone when the code runs.
fn in_type(mut node: Node<'_>) -> bool {
    while let Some(parent) = node.parent() {
        match parent.kind() {
            "type_query" | "nested_type_identifier" => return true,
            "member_expression" | "nested_identifier" => node = parent,
            _ => return false,
        }
    }
    false
}

impl Walker<'_> {
    fn follow(&mut self, file: usize, spec: &str, pick: &Pick, registration: bool) {
        let path = &self.analysis.paths[file];
        match self.analysis.aliases.resolve(self.root, path, spec) {
            Import::File(target) => {
                let holds_a_function = self
                    .analysis
                    .id_of(&target)
                    .is_some_and(|id| self.function_files.contains(&id));
                if registration && holds_a_function {
                    return;
                }
                if !self.by_name {
                    return self.queue_file(target);
                }
                match pick {
                    Pick::Namespace => self.queue_file(target),
                    Pick::Default => self.queue_export(target, "default"),
                    Pick::Member(name) => self.queue_export(target, name),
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

    fn queue_export(&mut self, path: String, name: &str) {
        let export = (path, name.to_owned());
        if self.exported.insert(export.clone()) {
            self.queue.push(Work::Export(export.0, export.1));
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

    fn bindings_of(&mut self, file: usize) -> Rc<Bindings> {
        let source = &self.analysis.files[file];
        self.bindings
            .entry(file)
            .or_insert_with(|| Rc::new(bindings(source)))
            .clone()
    }

    fn outline_of(&mut self, file: usize) -> Rc<Outline> {
        if let Some(found) = self.outlines.get(&file) {
            return found.clone();
        }
        let bindings = self.bindings_of(file);
        let source = &self.analysis.files[file];
        let mut nodes = Vec::new();
        pc_js::walk(source.root(), &mut |n| nodes.push(n));
        self.charge(nodes.len());
        let found = Rc::new(outline(source, &bindings, &nodes));
        self.outlines.insert(file, found.clone());
        found
    }

    fn target_of(&self, file: usize, spec: &str) -> Option<usize> {
        let path = &self.analysis.paths[file];
        match self.analysis.aliases.resolve(self.root, path, spec) {
            Import::File(target) => self.analysis.id_of(&target),
            _ => None,
        }
    }

    /// Whether `name` is found among the exports of a file, or cannot be ruled out.
    fn provides(&mut self, file: usize, name: &str, visited: &mut HashSet<usize>) -> bool {
        if !visited.insert(file) {
            return false;
        }
        let outline = self.outline_of(file);
        outline.opaque
            || outline.names.contains_key(name)
            || outline.stars.iter().any(|spec| {
                self.target_of(file, spec)
                    .is_some_and(|t| self.provides(t, name, visited))
            })
    }

    /// A default import of CommonJS, or of a module without a default export, is the
    /// module itself.
    fn effective(&mut self, file: usize, spec: &str, pick: &Pick) -> Pick {
        if *pick == Pick::Default
            && let Some(target) = self.target_of(file, spec)
            && (!self.outline_of(target).esm
                || !self.provides(target, "default", &mut HashSet::new()))
        {
            return Pick::Namespace;
        }
        pick.clone()
    }

    /// Follows what `name` stands for: where it is read, or, without a node, where the file
    /// exports it. `own` is the part being read, which is not queued again.
    fn refer(
        &mut self,
        file: usize,
        name: &str,
        node: Option<Node<'_>>,
        own: (usize, usize),
        registration: bool,
    ) {
        let analysis = self.analysis;
        let source = &analysis.files[file];
        let bindings = self.bindings_of(file);
        let Some(list) = bindings.get(name) else {
            return;
        };
        if !self.charge(list.len()) {
            return;
        }
        let end = source.root().end_byte();
        let mut top_level = false;
        for ((from, to), bound) in list {
            if node.is_some_and(|n| !(*from..*to).contains(&n.start_byte())) {
                continue;
            }
            top_level |= *from == 0 && *to == end;
            match bound {
                Bound::Import(spec, pick) => {
                    if self.by_name && node.is_some_and(|n| is_binding_site(n) || in_type(n)) {
                        continue;
                    }
                    let pick = match (self.effective(file, spec, pick), node) {
                        (Pick::Namespace, Some(n)) => read_off(source, n),
                        (pick, _) => pick,
                    };
                    self.follow(file, spec, &pick, registration);
                }
                // Not the declaration being read; nor, at load, one the statement holds, or
                // walking it again would count as the endpoint referring to it.
                Bound::Declaration(start, end)
                    if (*start, *end) != own
                        && !(self.loading && own.0 <= *start && *end <= own.1) =>
                {
                    self.queue_part((file, *start, *end), registration);
                }
                Bound::Declaration(..) => {}
            }
        }
        // What the file's functions put into one of its own variables is part of it.
        if top_level && self.by_name {
            let outline = self.outline_of(file);
            let writers = outline.writers.get(name).map_or(&[][..], Vec::as_slice);
            if !self.charge(writers.len()) {
                return;
            }
            for &(start, end) in writers {
                if (start, end) != own {
                    self.queue_part((file, start, end), registration);
                }
            }
        }
    }

    /// Marks a file as used in part. What it imports only for effect runs either way.
    fn open(&mut self, file: usize) {
        self.usage.files.insert(self.analysis.paths[file].clone());
        if !self.opened.insert(file) {
            return;
        }
        if self.by_name {
            self.queue.push(Work::Load(file));
        }
        let analysis = self.analysis;
        let source = &analysis.files[file];
        for statement in named(source.root()) {
            let spec = match statement.kind() {
                "import_statement" if statement.named_child_count() == 1 => {
                    field(statement, "source").and_then(|s| pc_js::string_value(source, s))
                }
                "expression_statement" => named(statement)
                    .first()
                    .and_then(|e| loaded(source, *e))
                    .map(|(spec, _)| spec),
                _ => None,
            };
            if let Some(spec) = spec {
                self.follow(file, &spec, &Pick::Namespace, false);
            }
        }
    }

    /// What loading a file does: its own statements and functions that register
    /// something elsewhere, and the same for every module it loads.
    fn effects(&mut self, file: usize) {
        let analysis = self.analysis;
        // A file that registers routes loads what serves the other routes.
        if analysis.registrars.contains(&file) || !self.ran.insert(file) {
            return;
        }
        let outline = self.outline_of(file);
        if !outline.load.is_empty() || !outline.registers.is_empty() {
            self.open(file);
            let facts = &analysis.facts[file];
            self.usage.env.extend(facts.env.keys().cloned());
            if facts.dynamic_require || facts.aliased_import {
                self.queue_file(analysis.paths[file].clone());
            }
            for &(start, end) in &outline.load {
                self.queue.push(Work::AtLoad((file, start, end)));
            }
            for &(start, end) in &outline.registers {
                self.queue_part((file, start, end), false);
            }
        }
        for spec in &outline.imports {
            if let Some(target) = self.target_of(file, spec) {
                self.queue.push(Work::Load(target));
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
        for node in nodes {
            if self.visits > MAX_VISITS {
                return;
            }
            match node.kind() {
                "identifier" | "shorthand_property_identifier" => {
                    let name = source.text(node);
                    self.refer(file, name, Some(node), (start, end), registration);
                }
                "call_expression" => {
                    match file_access(source, node) {
                        Some(FileAccess::View) => self.usage.renders = true,
                        Some(FileAccess::BuiltPath) => self.usage.builds_paths = true,
                        None => {}
                    }
                    if !self.loading {
                        self.usage.reads.extend(read_file(source, node));
                    }
                    self.load(file, source, node, registration);
                }
                "member_expression" | "subscript_expression" => {
                    self.own_export(file, source, node);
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
                "string" | "template_string" if !is_specifier(source, node) => {
                    let text = source.text(node);
                    let inner = text.get(1..text.len().saturating_sub(1));
                    let inner = inner.unwrap_or_default().to_owned();
                    if !self.loading {
                        self.usage.names.insert(inner.clone());
                    }
                    self.usage.strings.insert(inner);
                }
                _ => {}
            }
        }
    }

    /// `exports.name` read inside a CommonJS file: its own export of that name.
    fn own_export(&mut self, file: usize, source: &SourceFile, node: Node<'_>) {
        let Some(object) = field(node, "object") else {
            return;
        };
        let name = field(node, "property").map(|p| source.text(p).to_owned());
        // `this.x` in a function of an exported object is that object's `x`.
        if object.kind() == "this"
            && let Some(name) = name
        {
            if self.by_name && self.outline_of(file).names.contains_key(&name) {
                let path = self.analysis.paths[file].clone();
                self.queue_export(path, &name);
            }
            return;
        }
        let of_exports = matches!(source.text(object), "exports" | "module.exports");
        let assigned = node
            .parent()
            .is_some_and(|p| p.kind() == "assignment_expression" && field(p, "left") == Some(node));
        if !of_exports || assigned {
            return;
        }
        if let Pick::Member(name) = read_off(source, object) {
            let path = self.analysis.paths[file].clone();
            self.queue_export(path, &name);
        }
    }

    /// A `require()` or `import()` written inside the code that is used.
    fn load(&mut self, file: usize, source: &SourceFile, call: Node<'_>, registration: bool) {
        let Some(spec) = required(source, call) else {
            return;
        };
        let at = wrapped(call);
        let is_import = field(call, "function").is_some_and(|f| f.kind() == "import");
        if !self.by_name {
            return self.follow(file, &spec, &Pick::Namespace, registration);
        }
        let pick = match at.parent() {
            // Bound to names: how those are used decides.
            Some(p) if p.kind() == "variable_declarator" && field(p, "value") == Some(at) => return,
            // `import('x').then(..)` hands the whole module on.
            Some(p)
                if is_import && field(p, "property").is_some_and(|n| source.text(n) == "then") =>
            {
                Pick::Namespace
            }
            _ => read_off(source, call),
        };
        self.follow(file, &spec, &pick, registration);
    }

    /// What one export of a file needs: its own code, what that names, and what loading
    /// the file does.
    fn export(&mut self, path: String, name: &str) {
        let analysis = self.analysis;
        let Some(id) = analysis.id_of(&path) else {
            return self.whole(path);
        };
        let facts = &analysis.facts[id];
        if facts.dynamic_require || facts.aliased_import {
            return self.whole(path);
        }
        let outline = self.outline_of(id);
        if outline.opaque || !self.provides(id, name, &mut HashSet::new()) {
            return self.whole(path);
        }
        self.open(id);
        let Some(providers) = outline.names.get(name) else {
            for spec in &outline.stars {
                if let Some(target) = self.target_of(id, spec)
                    && self.provides(target, name, &mut HashSet::new())
                {
                    self.queue_export(analysis.paths[target].clone(), name);
                }
            }
            return;
        };
        for provider in providers {
            match provider {
                Provider::Code((start, end)) => self.queue_part((id, *start, *end), false),
                Provider::Local(local) => self.refer(id, local, None, (0, 0), false),
                Provider::From(spec, pick) => {
                    let pick = self.effective(id, spec, pick);
                    self.follow(id, spec, &pick, false);
                }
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
        self.usage.builds_paths |= facts.builds_paths;
        self.usage.renders |= facts.renders;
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
                Work::AtLoad(span) => {
                    self.loading = true;
                    self.part(span, false);
                    self.loading = false;
                }
                Work::File(path) => self.whole(path),
                Work::Export(path, name) => self.export(path, &name),
                Work::Load(file) => self.effects(file),
            }
        }
    }
}

/// What the endpoint uses, followed by name.
pub(crate) fn usage(root: &Path, analysis: &Analysis, route: &Route) -> Usage {
    walk(root, analysis, route, true)
}

/// What it uses if every file it reaches counts whole. A net under [`usage`]: what only
/// this finds is not certain to be unused.
pub(crate) fn whole_files(root: &Path, analysis: &Analysis, route: &Route) -> Usage {
    walk(root, analysis, route, false)
}

fn walk(root: &Path, analysis: &Analysis, route: &Route, by_name: bool) -> Usage {
    let mut walker = Walker {
        by_name,
        loading: false,
        root,
        analysis,
        function_files: route.functions.iter().map(|f| f.0).collect(),
        bindings: HashMap::new(),
        outlines: HashMap::new(),
        queue: Vec::new(),
        seen: HashSet::new(),
        queued: HashSet::new(),
        exported: HashSet::new(),
        opened: BTreeSet::new(),
        ran: HashSet::new(),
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
    walker.usage.exact = by_name;
    walker.usage
}
