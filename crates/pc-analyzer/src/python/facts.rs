//! What one file imports, reads and names.

use super::modules::{Modules, Target};
use super::syntax::{Args, children, field, string_value, unwrapped, walk};
use pc_js::SourceFile;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use tree_sitter::Node;

/// What a variable has to look like for the app to accept it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EnvKind {
    Text,
    Number,
    Flag,
    Url,
    Email,
    /// A list written as JSON.
    List,
}

#[derive(Debug, Clone)]
pub(crate) struct EnvRead {
    pub kind: EnvKind,
    /// What the code uses when it is not set, if that is written out.
    pub default: Option<String>,
    /// The app does not start without it.
    pub required: bool,
}

/// One name an import binds.
pub(crate) struct Import {
    /// The project file it leads to.
    pub file: usize,
    /// The names taken from it; `None` for the module itself under `local`.
    pub names: Option<Vec<String>>,
    /// Those of them that go by another name here: that name, and theirs.
    pub renamed: Vec<(String, String)>,
    pub local: String,
}

#[derive(Default)]
pub(crate) struct Facts {
    pub imports: Vec<Import>,
    /// Project files that loading this one loads, `__init__.py` files included.
    pub files: BTreeSet<usize>,
    /// First parts of imports that are not in the project.
    pub packages: BTreeSet<String>,
    /// Relative imports that lead nowhere.
    pub unresolved: BTreeSet<String>,
    pub env: BTreeMap<String, EnvRead>,
    pub strings: BTreeSet<String>,
    /// Files read by a name that is written out.
    pub reads: BTreeSet<String>,
    pub writes: BTreeSet<String>,
    /// Loads or runs code by a name that cannot be read.
    pub dynamic: bool,
    /// The folders that absolute imports of project modules were found from.
    pub bases: Vec<String>,
    /// Outside hosts that are written as addresses.
    pub hosts: BTreeSet<String>,
}

pub(crate) fn facts(modules: &Modules, id: usize, source: &SourceFile) -> Facts {
    let mut facts = Facts::default();
    let from = modules.paths[id].as_str();
    // What `open(...)` and `Path(...)` are given.
    // Kept on the way down: asking a node for its parent starts from the root every time,
    // which in very deep source takes longer than anyone waits.
    let mut casts: HashMap<usize, EnvKind> = HashMap::new();
    let mut assigned: HashSet<usize> = HashSet::new();
    walk(source.root(), &mut |node| {
        match node.kind() {
            "assignment" => assigned.extend(field(node, "left").map(|l| l.id())),
            "import_statement" => import(modules, from, source, node, &mut facts),
            "import_from_statement" => import_from(modules, from, source, node, &mut facts),
            "string" => {
                if let Some(text) = string_value(source, node)
                    && !text.is_empty()
                    && text.len() <= 200
                {
                    host(&text, &mut facts.hosts);
                    facts.strings.insert(text);
                }
            }
            "call" => {
                // `int(os.getenv("WORKERS"))`
                let kind = match field(node, "function").map(|f| source.text(f)) {
                    Some("int" | "float") => Some(EnvKind::Number),
                    Some("bool") => Some(EnvKind::Flag),
                    _ => None,
                };
                if let (Some(kind), Some(list)) = (kind, field(node, "arguments")) {
                    casts.extend(children(list).into_iter().map(|a| (a.id(), kind)));
                }
                let cast = casts.get(&node.id()).copied();
                call(source, node, cast, &mut facts);
            }
            "subscript" => {
                if field(node, "value").is_some_and(|v| is_environ(source, v))
                    && let Some(name) = field(node, "subscript")
                    && let Some(name) = string_value(source, name)
                    // `os.environ["X"] = ..` sets it, and `del` removes it.
                    && !assigned.contains(&node.id())
                {
                    read_env(&mut facts, name, EnvKind::Text, None, true);
                }
            }
            _ => {}
        }
        true
    });
    facts
}

fn read_env(
    facts: &mut Facts,
    name: String,
    kind: EnvKind,
    default: Option<String>,
    required: bool,
) {
    let usable = !name.is_empty()
        && name.len() <= 100
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !usable {
        return;
    }
    let entry = facts.env.entry(name).or_insert(EnvRead {
        kind,
        default: None,
        required: false,
    });
    if entry.kind == EnvKind::Text {
        entry.kind = kind;
    }
    entry.default = entry.default.take().or(default);
    entry.required |= required;
}

fn is_environ(source: &SourceFile, node: Node<'_>) -> bool {
    matches!(source.text(node), "os.environ" | "environ")
}

fn call(source: &SourceFile, node: Node<'_>, cast: Option<EnvKind>, facts: &mut Facts) {
    let Some(function) = field(node, "function") else {
        return;
    };
    let written = source.text(function);
    let args = Args::of(source, node);
    let text = |n: Option<Node<'_>>| n.and_then(|n| string_value(source, n));
    let literal = |n: Node<'_>| {
        let n = unwrapped(n);
        string_value(source, n).or_else(|| match n.kind() {
            "integer" | "float" => Some(source.text(n).to_owned()),
            "true" => Some("true".to_owned()),
            "false" => Some("false".to_owned()),
            _ => None,
        })
    };
    let kind = cast.unwrap_or(EnvKind::Text);
    match written {
        "os.getenv" | "getenv" | "os.environ.get" | "environ.get" => {
            if let Some(name) = text(args.get(0, "key")) {
                let default = args.get(1, "default").and_then(literal);
                let kind = match (kind, &default) {
                    (EnvKind::Text, Some(d)) if d.parse::<i64>().is_ok() => EnvKind::Number,
                    (kind, _) => kind,
                };
                read_env(facts, name, kind, default, false);
            }
        }
        // `decouple` and Starlette's `Config`.
        "config" => {
            if let Some(name) = text(args.positional.first().copied())
                && name.chars().all(|c| !c.is_ascii_lowercase())
            {
                let cast = args.named("cast").map(|c| source.text(c));
                let kind = match cast {
                    Some("int" | "float") => EnvKind::Number,
                    Some("bool") => EnvKind::Flag,
                    _ => kind,
                };
                let default = args.get(1, "default").and_then(literal);
                let required = default.is_none() && args.named("default").is_none();
                read_env(facts, name, kind, default, required);
            }
        }
        "open" | "io.open" => {
            if let Some(path) = text(args.get(0, "file")) {
                let mode = text(args.get(1, "mode")).unwrap_or_default();
                if mode.contains(['w', 'a', 'x', '+']) {
                    facts.writes.insert(path);
                } else {
                    facts.reads.insert(path);
                }
            }
        }
        "importlib.import_module" | "import_module" | "__import__" | "importlib.__import__" => {
            facts.dynamic |= text(args.get(0, "name")).is_none();
        }
        "exec" => facts.dynamic = true,
        _ => {}
    }
}

fn host(text: &str, hosts: &mut BTreeSet<String>) {
    let Some(rest) = ["https://", "http://"]
        .iter()
        .find_map(|p| text.strip_prefix(p))
    else {
        return;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    // Never a password that an address may hold.
    let host = host.rsplit('@').next().unwrap_or_default();
    let host = host.split(':').next().unwrap_or_default();
    let outside = host.contains('.')
        && host.len() <= 100
        && !host.contains(['{', '%', ' '])
        && !["127.", "0.0.0.0", "10.", "192.168."]
            .iter()
            .any(|p| host.starts_with(p))
        && ![
            "example.com",
            "example.org",
            "localhost",
            ".invalid",
            ".local",
            ".test",
        ]
        .iter()
        .any(|s| host.ends_with(s));
    if outside && hosts.len() < 20 {
        hosts.insert(host.to_owned());
    }
}

/// `target` and what loading it runs first.
fn add_files(modules: &Modules, target: usize, facts: &mut Facts) {
    facts.files.insert(target);
    facts
        .files
        .extend(modules.packages_of(&modules.paths[target]));
}

fn import(modules: &Modules, from: &str, source: &SourceFile, node: Node<'_>, facts: &mut Facts) {
    for name in children(node) {
        let (dotted, alias) = match name.kind() {
            "dotted_name" => (source.text(name), None),
            "aliased_import" => {
                let (Some(of), Some(alias)) = (field(name, "name"), field(name, "alias")) else {
                    continue;
                };
                (source.text(of), Some(source.text(alias)))
            }
            _ => continue,
        };
        let (target, base) = modules.absolute(from, dotted);
        facts.bases.extend(base);
        match target {
            Target::File(target) => {
                add_files(modules, target, facts);
                facts.imports.push(Import {
                    file: target,
                    names: None,
                    renamed: Vec::new(),
                    // `import a.b.c` is used as `a.b.c.name`.
                    local: alias.unwrap_or(dotted).to_owned(),
                });
            }
            Target::Folder(_) => {}
            _ => {
                let first = dotted.split('.').next().unwrap_or(dotted);
                // A folder without `__init__.py` does not hide an installed package.
                if !matches!(modules.absolute(from, first).0, Target::File(_)) {
                    facts.packages.insert(dotted.to_owned());
                }
            }
        }
    }
}

fn import_from(
    modules: &Modules,
    from: &str,
    source: &SourceFile,
    node: Node<'_>,
    facts: &mut Facts,
) {
    let Some(module) = field(node, "module_name") else {
        return;
    };
    let text = source.text(module);
    let target = if module.kind() == "relative_import" {
        let level = text.len() - text.trim_start_matches('.').len();
        modules.relative(from, level, text.trim_start_matches('.').trim())
    } else {
        let (target, base) = modules.absolute(from, text);
        facts.bases.extend(base);
        target
    };
    // The names taken, with the name each goes by here.
    let mut names = HashMap::new();
    let mut everything = false;
    for part in children(node) {
        if part == module {
            continue;
        }
        match part.kind() {
            "dotted_name" => {
                names.insert(source.text(part), source.text(part));
            }
            "aliased_import" => {
                if let (Some(of), Some(alias)) = (field(part, "name"), field(part, "alias")) {
                    names.insert(source.text(of), source.text(alias));
                }
            }
            "wildcard_import" => everything = true,
            _ => {}
        }
    }
    let folder = match &target {
        Target::File(id) => {
            add_files(modules, *id, facts);
            let path = &modules.paths[*id];
            path.ends_with("__init__.py")
                .then(|| super::modules::parent(path).to_owned())
        }
        Target::Folder(folder) => Some(folder.clone()),
        Target::External(dotted) => {
            let first = dotted.split('.').next().unwrap_or(dotted);
            if !matches!(modules.absolute(from, first).0, Target::File(_)) {
                // `google` is a namespace of many packages: the name taken says which.
                if matches!(dotted.as_str(), "google" | "google.cloud") {
                    for name in names.keys() {
                        facts.packages.insert(format!("{dotted}.{name}"));
                    }
                }
                facts.packages.insert(dotted.clone());
            }
            return;
        }
        Target::Missing(written) => {
            facts.unresolved.insert(written.clone());
            return;
        }
    };
    let mut names: Vec<(&str, &str)> = names.into_iter().collect();
    names.sort_unstable();
    let mut taken = Vec::new();
    let mut renamed = Vec::new();
    // `from alembic import context` next to a folder `alembic/` of migrations: nothing
    // taken is in the folder, so it is the installed package.
    if let Target::Folder(folder) = &target
        && module.kind() != "relative_import"
        && !names.is_empty()
        && names
            .iter()
            .all(|(n, _)| modules.member(folder, n).is_none())
    {
        facts.packages.insert(folder.replace('/', "."));
    }
    for (name, local) in names {
        // A name of a package may be one of its modules.
        match folder.as_deref().and_then(|f| modules.member(f, name)) {
            Some(Target::File(module)) => {
                add_files(modules, module, facts);
                facts.imports.push(Import {
                    file: module,
                    names: None,
                    renamed: Vec::new(),
                    local: local.to_owned(),
                });
            }
            _ => {
                taken.push(name.to_owned());
                if name != local {
                    renamed.push((local.to_owned(), name.to_owned()));
                }
            }
        }
    }
    if let Target::File(id) = target
        && (!taken.is_empty() || everything)
    {
        if everything {
            taken.push("*".to_owned());
        }
        facts.imports.push(Import {
            file: id,
            names: Some(taken),
            renamed,
            local: String::new(),
        });
    }
}

/// How the names of a module are used: every attribute read off `local`, or `None` if it
/// is used in another way too.
pub(crate) fn attributes_of(source: &SourceFile, local: &str) -> Option<BTreeSet<String>> {
    let mut found = BTreeSet::new();
    let mut whole = false;
    // The `name` of `a.name` is another thing, also when it reads like `local`.
    let mut attribute_names = HashSet::new();
    walk(source.root(), &mut |node| {
        if matches!(node.kind(), "import_statement" | "import_from_statement") {
            return false;
        }
        if node.kind() == "attribute"
            && let (Some(object), Some(name)) = (field(node, "object"), field(node, "attribute"))
        {
            attribute_names.insert(name.id());
            if matches!(object.kind(), "identifier" | "attribute") && source.text(object) == local {
                found.insert(source.text(name).to_owned());
                return false;
            }
        }
        if matches!(node.kind(), "identifier" | "attribute")
            && source.text(node) == local
            && !attribute_names.contains(&node.id())
        {
            whole = true;
            return false;
        }
        true
    });
    (!whole).then_some(found)
}
