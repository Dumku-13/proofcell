//! What each source file needs: imports, environment variables, literals, outside servers.

use crate::aliases::Aliases;
use crate::hosts::{Hosts, hosts};
use pc_js::{Import, SourceFile};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use tree_sitter::Node;

use crate::interp::{field, named, unwrap_expr};

#[derive(Default)]
pub(crate) struct Facts {
    /// Project files this one imports, statically or lazily.
    pub files: BTreeSet<String>,
    pub packages: BTreeSet<String>,
    pub builtins: BTreeSet<String>,
    /// Relative imports with nothing behind them.
    pub unresolved: BTreeSet<String>,
    /// Environment variables read, with the line of the first read.
    pub env: BTreeMap<String, u32>,
    /// Every short string literal, for view engines, static folders and the like.
    pub strings: BTreeSet<String>,
    /// Outside servers the file may send requests to.
    pub hosts: Hosts,
    /// `require(variable)`: anything might be loaded.
    pub dynamic_require: bool,
    /// An import that looks like a path alias, which we cannot resolve.
    pub aliased_import: bool,
    /// Reads or serves files by a name that is only known when it runs.
    pub builds_paths: bool,
    /// Renders a view.
    pub renders: bool,
    /// Files it reads, and files it writes, by a name the code says.
    pub reads: BTreeSet<String>,
    pub writes: BTreeSet<String>,
}

pub(crate) fn facts(root: &Path, file: &SourceFile, aliases: &Aliases) -> Facts {
    let mut facts = Facts::default();
    let mut env_objects = BTreeSet::new();
    let mut nodes = Vec::new();
    pc_js::walk(file.root(), &mut |n| nodes.push(n));

    // `const env = process.env` and `const { A } = process.env`.
    for node in &nodes {
        if node.kind() != "variable_declarator" {
            continue;
        }
        let (Some(name), Some(value)) = (field(*node, "name"), field(*node, "value")) else {
            continue;
        };
        if !is_process_env(file, value) {
            continue;
        }
        match name.kind() {
            "identifier" => {
                env_objects.insert(file.text(name).to_owned());
            }
            "object_pattern" => {
                for part in named(name) {
                    let key = match part.kind() {
                        "shorthand_property_identifier_pattern" => Some(part),
                        "pair_pattern" => field(part, "key"),
                        "object_assignment_pattern" => field(part, "left"),
                        _ => None,
                    };
                    if let Some(key) = key {
                        let key = file.text(key).trim_matches(['"', '\'']);
                        facts.env.entry(key.to_owned()).or_insert(file.line(part));
                    }
                }
            }
            _ => {}
        }
    }

    facts.hosts = hosts(file, &nodes);

    for node in nodes {
        match node.kind() {
            "import_statement" | "export_statement" => {
                if node.child(1).is_some_and(|c| c.kind() == "type") {
                    continue;
                }
                let source = field(node, "source").or_else(|| {
                    named(node)
                        .iter()
                        .find(|c| c.kind() == "import_require_clause")
                        .and_then(|c| field(*c, "source").or_else(|| named(*c).last().copied()))
                });
                if let Some(spec) = source.and_then(|s| pc_js::string_value(file, s)) {
                    add_import(root, file, aliases, &spec, &mut facts);
                }
            }
            "call_expression" => {
                let Some(callee) = field(node, "function") else {
                    continue;
                };
                match file_access(file, node) {
                    Some(FileAccess::View) => facts.renders = true,
                    Some(FileAccess::BuiltPath) => facts.builds_paths = true,
                    None => {}
                }
                facts.reads.extend(read_file(file, node));
                facts.writes.extend(named_file(file, node, &WRITES));
                let is_require = callee.kind() == "import" || file.text(callee) == "require";
                if !is_require {
                    continue;
                }
                let arg = field(node, "arguments").and_then(|a| named(a).first().copied());
                match arg.and_then(|a| pc_js::string_value(file, a)) {
                    Some(spec) => add_import(root, file, aliases, &spec, &mut facts),
                    None => facts.dynamic_require = true,
                }
            }
            "member_expression" | "subscript_expression" => {
                let Some(object) = field(node, "object") else {
                    continue;
                };
                if !is_process_env(file, object) && !env_objects.contains(file.text(object)) {
                    continue;
                }
                let name = match field(node, "property") {
                    Some(p) => Some(file.text(p).to_owned()),
                    None => field(node, "index").and_then(|i| pc_js::string_value(file, i)),
                };
                if let Some(name) = name {
                    facts.env.entry(name).or_insert(file.line(node));
                }
            }
            "string" | "template_string" => {
                let text = file.text(node);
                let inner = text
                    .get(1..text.len().saturating_sub(1))
                    .unwrap_or_default();
                // Import paths name modules, not files to read.
                if !inner.is_empty() && inner.len() <= 200 && !is_specifier(file, node) {
                    facts.strings.insert(inner.to_owned());
                }
            }
            _ => {}
        }
    }
    facts
}

/// How a call gets at files of the project, where the strings in the code do not say which.
pub(crate) enum FileAccess {
    View,
    BuiltPath,
}

/// Calls whose first argument is a file or folder to read or serve.
const READS: [&str; 22] = [
    "readFile",
    "readFileSync",
    "createReadStream",
    "readdir",
    "readdirSync",
    "opendir",
    "open",
    "openSync",
    "stat",
    "statSync",
    "lstat",
    "lstatSync",
    "access",
    "accessSync",
    "exists",
    "existsSync",
    "sendFile",
    "sendfile",
    "download",
    "static",
    "serveIndex",
    "renderFile",
];

pub(crate) fn file_access(file: &SourceFile, call: Node<'_>) -> Option<FileAccess> {
    let callee = field(call, "function")?;
    let arguments = field(call, "arguments").map(named).unwrap_or_default();
    let method = file.text(field(callee, "property").unwrap_or(callee));
    if method == "render" && callee.kind() == "member_expression" {
        return Some(FileAccess::View);
    }
    let built = if READS.contains(&method) {
        arguments.first().is_some_and(|a| !is_fixed(file, *a))
    } else {
        // A path put together from parts, whatever then takes it. `resolve` alone is too
        // often a promise's.
        matches!(
            file.text(callee),
            "path.join" | "path.resolve" | "path.posix.join" | "join"
        ) && arguments.iter().any(|a| !is_fixed(file, *a))
    };
    built.then_some(FileAccess::BuiltPath)
}

/// Calls that need the file named first to be there. Not those that ask whether it is.
const NEEDS: [&str; 6] = [
    "readFile",
    "readFileSync",
    "createReadStream",
    "sendFile",
    "sendfile",
    "download",
];
const WRITES: [&str; 5] = [
    "writeFile",
    "writeFileSync",
    "createWriteStream",
    "appendFile",
    "appendFileSync",
];

/// The file a call reads, from the project's folder, if the code says which.
pub(crate) fn read_file(file: &SourceFile, call: Node<'_>) -> Option<String> {
    named_file(file, call, &NEEDS)
}

fn named_file(file: &SourceFile, call: Node<'_>, methods: &[&str]) -> Option<String> {
    let callee = field(call, "function")?;
    let method = file.text(field(callee, "property").unwrap_or(callee));
    if !methods.contains(&method) {
        return None;
    }
    let first = named(field(call, "arguments")?).first().copied()?;
    let path = fixed_path(file, first)?;
    let inside = path.strip_prefix(PROJECT);
    // Express refuses a relative path here, unless `root` says from where.
    if method == "sendFile" && inside.is_none() {
        return None;
    }
    let path = match inside {
        Some(rest) => rest.strip_prefix('/')?,
        None => &path,
    };
    crate::config::clean_relative(path)
}

/// Stands for the project's folder in a fixed path. The app runs there.
const PROJECT: &str = "/<project>";

/// Whether what it says can be read off the code.
fn is_fixed(file: &SourceFile, node: Node<'_>) -> bool {
    fixed_path(file, node).is_some()
}

/// The path an expression stands for, if it can be read off the code.
fn fixed_path(file: &SourceFile, node: Node<'_>) -> Option<String> {
    let node = unwrap_expr(node);
    match node.kind() {
        "string" | "template_string" => pc_js::string_value(file, node),
        "identifier" => match file.text(node) {
            "__filename" => Some(format!("{PROJECT}/{}", file.path)),
            "__dirname" => Some(match file.path.rsplit_once('/') {
                Some((folder, _)) => format!("{PROJECT}/{folder}"),
                None => PROJECT.to_owned(),
            }),
            _ => None,
        },
        "binary_expression" => {
            let side = |side| fixed_path(file, field(node, side)?);
            Some(side("left")? + &side("right")?)
        }
        "call_expression" => {
            let callee = file.text(field(node, "function")?);
            let parts = named(field(node, "arguments")?);
            let parts: Option<Vec<String>> = parts.iter().map(|p| fixed_path(file, *p)).collect();
            match callee {
                "process.cwd" => Some(PROJECT.to_owned()),
                "path.join" | "path.posix.join" | "join" => Some(parts?.join("/")),
                "path.resolve" => {
                    let from = |path: String, part: String| match part.starts_with('/') {
                        true => part,
                        false => path + "/" + &part,
                    };
                    Some(parts?.into_iter().fold(PROJECT.to_owned(), from))
                }
                _ => None,
            }
        }
        _ => None,
    }
}

pub(crate) fn is_specifier(file: &SourceFile, node: Node<'_>) -> bool {
    let Some(parent) = node.parent() else {
        return false;
    };
    match parent.kind() {
        "import_statement" | "export_statement" | "import_require_clause" => true,
        "arguments" => parent
            .parent()
            .and_then(|call| field(call, "function"))
            .is_some_and(|f| f.kind() == "import" || file.text(f) == "require"),
        _ => false,
    }
}

fn is_process_env(file: &SourceFile, node: Node<'_>) -> bool {
    let mut node = unwrap_expr(node);
    // `process.env || {}`
    while node.kind() == "binary_expression" {
        let Some(left) = field(node, "left") else {
            return false;
        };
        node = unwrap_expr(left);
    }
    node.kind() == "member_expression" && file.text(node) == "process.env"
}

fn add_import(root: &Path, file: &SourceFile, aliases: &Aliases, spec: &str, facts: &mut Facts) {
    let resolved = aliases.resolve(root, &file.path, spec);
    // `@/x`, `~/x` and `#x` are aliases by convention, not packages.
    if !matches!(resolved, Import::File(_))
        && (spec.starts_with("@/") || spec.starts_with("~/") || spec.starts_with('#'))
    {
        facts.aliased_import = true;
        return;
    }
    match resolved {
        Import::File(path) => {
            facts.files.insert(path);
        }
        Import::Package(name) => {
            facts.packages.insert(name);
        }
        Import::Builtin(name) => {
            facts.builtins.insert(name);
        }
        Import::Missing(spec) => {
            facts.unresolved.insert(spec);
        }
    }
}
