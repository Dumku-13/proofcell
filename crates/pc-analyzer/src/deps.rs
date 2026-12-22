//! What each source file needs: imports, environment variables, literals, outbound URLs.

use crate::aliases::Aliases;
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
    /// Hosts of literal `http(s)://` URLs.
    pub hosts: BTreeSet<String>,
    /// `require(variable)`: anything might be loaded.
    pub dynamic_require: bool,
    /// An import that looks like a path alias, which we cannot resolve.
    pub aliased_import: bool,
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
                if let Some(rest) = inner
                    .strip_prefix("http://")
                    .or_else(|| inner.strip_prefix("https://"))
                {
                    let host = rest.split(['/', '?', '#', ':']).next().unwrap_or_default();
                    if host.contains('.') && !host.contains('$') && !is_local_host(host) {
                        facts.hosts.insert(host.to_owned());
                    }
                }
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

fn is_specifier(file: &SourceFile, node: Node<'_>) -> bool {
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

fn is_local_host(host: &str) -> bool {
    host == "127.0.0.1"
        || host == "0.0.0.0"
        || host.ends_with(".local")
        || host.starts_with("www.w3")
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
