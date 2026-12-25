//! What one endpoint uses, as opposed to what the app loads in order to start: followed by
//! name from its handler and dependencies, and by import from the files they are in.

use super::Project;
use super::facts::Import;
use super::routes::Route;
use super::syntax::{children, field, walk};
use std::collections::{BTreeSet, HashMap, HashSet};
use tree_sitter::Node;

/// Definitions followed before giving up and counting everything.
const MAX_DEFINITIONS: usize = 2_000;
const MAX_DOTTED: usize = 200;

#[derive(Default)]
pub(crate) struct Usage {
    /// Files a name the endpoint uses leads to.
    pub named: BTreeSet<usize>,
    /// Those, and every file that one of its functions' files imports.
    pub loaded: BTreeSet<usize>,
    /// Outside packages referred to by name, as imported.
    pub packages: BTreeSet<String>,
    /// The text of the code that is followed by name.
    pub text: String,
    /// Why this could not be told apart, so that everything counts as used.
    pub unknown: Option<&'static str>,
}

/// The top-level functions, classes and assignments of a module, by name. Made once per
/// file: looking through the module again for every name takes too long for large ones.
fn definitions<'a>(root: Node<'a>, source: &'a str) -> HashMap<&'a str, Vec<Node<'a>>> {
    let mut found: HashMap<&str, Vec<Node>> = HashMap::new();
    let text = |n: Node<'_>| source.get(n.byte_range()).unwrap_or_default();
    let mut blocks = vec![root];
    while let Some(block) = blocks.pop() {
        for statement in children(block) {
            match statement.kind() {
                "function_definition" | "class_definition" => {
                    if let Some(name) = field(statement, "name") {
                        found.entry(text(name)).or_default().push(statement);
                    }
                }
                "decorated_definition" => blocks.push(statement),
                "expression_statement" => {
                    for part in children(statement) {
                        if part.kind() == "assignment"
                            && let Some(left) = field(part, "left")
                        {
                            found.entry(text(left)).or_default().push(statement);
                        }
                    }
                }
                "if_statement" | "try_statement" | "with_statement" | "block" | "else_clause"
                | "except_clause" => blocks.push(statement),
                _ => {}
            }
        }
    }
    found
}

/// The names an import binds in a file, with where each leads.
struct Bound<'a> {
    imports: &'a [Import],
    /// `import x` and `from x import y` of outside packages: local name and dotted name.
    outside: &'a [(String, String)],
}

fn outside_names(project: &Project, file: usize) -> Vec<(String, String)> {
    let source = &project.files[file];
    let mut found = Vec::new();
    walk(source.root(), &mut |node| {
        let module = match node.kind() {
            "import_statement" => None,
            "import_from_statement" => match field(node, "module_name") {
                Some(module) => Some(source.text(module)),
                None => return false,
            },
            _ => return true,
        };
        let listed = children(node)
            .into_iter()
            .filter(|c| Some(*c) != field(node, "module_name"));
        for name in listed {
            let (of, local) = match name.kind() {
                "dotted_name" => (source.text(name), source.text(name)),
                "aliased_import" => match (field(name, "name"), field(name, "alias")) {
                    (Some(of), Some(alias)) => (source.text(of), source.text(alias)),
                    _ => continue,
                },
                _ => continue,
            };
            let dotted = module.unwrap_or(of);
            if project.facts[file].packages.contains(dotted) {
                let local = local.split('.').next().unwrap_or(local);
                found.push((local.to_owned(), dotted.to_owned()));
            }
        }
        false
    });
    found
}

pub(crate) fn usage(project: &Project, route: &Route) -> Usage {
    let mut usage = Usage::default();
    let mut todo: Vec<(usize, usize, usize)> = route.functions.clone();
    todo.extend(project.apps[route.app].hooks.iter().copied());
    let mut seen: HashSet<(usize, usize, usize)> = todo.iter().copied().collect();
    let roots: BTreeSet<usize> = todo.iter().map(|(file, _, _)| *file).collect();
    let mut outside: HashMap<usize, Vec<(String, String)>> = HashMap::new();
    let mut indexes: HashMap<usize, HashMap<&str, Vec<Node<'_>>>> = HashMap::new();
    let mut find = |file: usize, name: &str| {
        let index = indexes.entry(file).or_insert_with(|| {
            let source = &project.files[file];
            definitions(source.root(), &source.source)
        });
        index.get(name).cloned().unwrap_or_default()
    };
    while let Some((file, start, end)) = todo.pop() {
        if seen.len() > MAX_DEFINITIONS {
            usage.unknown = Some("its code is too large to follow");
            break;
        }
        usage.named.insert(file);
        let source = &project.files[file];
        let Some(node) = source.root().descendant_for_byte_range(start, end) else {
            continue;
        };
        let text = source.text(node);
        usage.text.push_str(text);
        usage.text.push('\n');
        for hidden in [
            "app.state",
            "request.state",
            "getattr(",
            "globals()",
            "importlib",
        ] {
            if text.contains(hidden) {
                usage.unknown = Some("it reaches things by names only known while the app runs");
            }
        }
        // `name` and `module.name`.
        let mut names: Vec<(String, Option<String>)> = Vec::new();
        walk(node, &mut |n| {
            match n.kind() {
                "identifier" => names.push((source.text(n).to_owned(), None)),
                "attribute" => {
                    if let (Some(object), Some(attribute)) =
                        (field(n, "object"), field(n, "attribute"))
                        && matches!(object.kind(), "identifier" | "attribute")
                        // No module is called by anything this long, and keeping every
                        // step of a very long chain would take the memory.
                        && object.byte_range().len() <= MAX_DOTTED
                    {
                        names.push((
                            source.text(object).to_owned(),
                            Some(source.text(attribute).to_owned()),
                        ));
                    }
                }
                _ => {}
            }
            true
        });
        let bound = Bound {
            imports: &project.facts[file].imports,
            outside: outside
                .entry(file)
                .or_insert_with(|| outside_names(project, file)),
        };
        // Each name once, however often it is written.
        names.sort_unstable();
        names.dedup();
        let mut wanted: BTreeSet<(usize, String)> = BTreeSet::new();
        for (name, attribute) in names {
            if let Some(attribute) = &attribute {
                for import in bound.imports.iter().filter(|i| i.names.is_none()) {
                    if import.local == name {
                        wanted.insert((import.file, attribute.clone()));
                    }
                }
                continue;
            }
            wanted.insert((file, name.clone()));
            for import in bound.imports {
                for (_, of) in import.renamed.iter().filter(|(local, _)| *local == name) {
                    wanted.insert((import.file, of.clone()));
                }
                match &import.names {
                    Some(listed) if listed.contains(&name) => {
                        wanted.insert((import.file, name.clone()));
                    }
                    // A name given another one, or everything: the whole module.
                    Some(listed) if listed.iter().any(|n| n == "*") => {
                        wanted.insert((import.file, name.clone()));
                    }
                    None if import.local == name => {
                        usage.named.insert(import.file);
                    }
                    _ => {}
                }
            }
            for (local, dotted) in bound.outside {
                if *local == name {
                    usage.packages.insert(dotted.clone());
                }
            }
        }
        for (target, name) in wanted {
            let found = find(target, &name);
            if found.is_empty() {
                // Passed on by another module: `from .users import get_user`.
                let passed = project.facts[target]
                    .imports
                    .iter()
                    .filter(|i| i.names.as_ref().is_some_and(|n| n.contains(&name)));
                for import in passed {
                    for node in find(import.file, &name) {
                        let span = (import.file, node.start_byte(), node.end_byte());
                        if seen.insert(span) {
                            todo.push(span);
                        }
                    }
                }
            }
            for node in found {
                let span = (target, node.start_byte(), node.end_byte());
                if seen.insert(span) {
                    todo.push(span);
                }
            }
        }
    }

    let mut queue: Vec<usize> = roots.into_iter().chain(usage.named.clone()).collect();
    while let Some(file) = queue.pop() {
        if usage.loaded.insert(file) {
            queue.extend(project.facts[file].files.iter().copied());
        }
    }
    usage
}
