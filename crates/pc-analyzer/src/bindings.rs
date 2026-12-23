//! The names a file declares or imports, and which part of a module each import stands for.

use crate::interp::{field, is_function_kind, named, unwrap_expr};
use pc_js::SourceFile;
use std::collections::HashMap;
use tree_sitter::Node;

/// Which part of a module a name stands for.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Pick {
    /// The module object: what is read off it decides.
    Namespace,
    Default,
    Member(String),
}

pub(crate) enum Bound {
    Import(String, Pick),
    Declaration(usize, usize),
}

/// A name a file declares, and the part of the file that sees it.
pub(crate) type Bindings = HashMap<String, Vec<((usize, usize), Bound)>>;

/// The `spec` of `require('spec')` or `import('spec')`, also behind `await` or `.member`,
/// with the first member read off it.
pub(crate) fn loaded(file: &SourceFile, node: Node<'_>) -> Option<(String, Option<String>)> {
    let mut node = unwrap_expr(node);
    let mut member = None;
    while node.kind() == "member_expression" {
        member = field(node, "property").map(|p| file.text(p).to_owned());
        node = unwrap_expr(field(node, "object")?);
    }
    Some((required(file, node)?, member))
}

/// The `spec` of exactly `require('spec')` or `import('spec')`.
pub(crate) fn required(file: &SourceFile, node: Node<'_>) -> Option<String> {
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

/// A name as written in an import or export list, where it may be a string.
pub(crate) fn plain(file: &SourceFile, node: Node<'_>) -> String {
    file.text(node).trim_matches(['"', '\'']).to_owned()
}

pub(crate) fn member_pick(name: String) -> Pick {
    if name == "default" {
        Pick::Default
    } else {
        Pick::Member(name)
    }
}

/// `import type` and `{ type X }` bring nothing that runs.
pub(crate) fn is_type_only(node: Node<'_>) -> bool {
    node.children(&mut node.walk()).any(|c| c.kind() == "type")
}

fn imported<'t>(file: &SourceFile, statement: Node<'t>) -> Vec<(Node<'t>, Pick)> {
    let mut names = Vec::new();
    if is_type_only(statement) {
        return names;
    }
    for clause in named(statement) {
        if clause.kind() == "import_require_clause" {
            names.extend(named(clause).first().map(|n| (*n, Pick::Namespace)));
        }
        if clause.kind() != "import_clause" {
            continue;
        }
        for part in named(clause) {
            match part.kind() {
                "identifier" => names.push((part, Pick::Default)),
                "namespace_import" => {
                    names.extend(named(part).first().map(|n| (*n, Pick::Namespace)));
                }
                "named_imports" => {
                    for one in named(part) {
                        let Some(name) = field(one, "name").filter(|_| !is_type_only(one)) else {
                            continue;
                        };
                        let bound = field(one, "alias").unwrap_or(name);
                        names.push((bound, member_pick(plain(file, name))));
                    }
                }
                _ => {}
            }
        }
    }
    names
}

/// Every name in a binding pattern.
pub(crate) fn pattern_names(pattern: Node<'_>) -> Vec<Node<'_>> {
    let mut names = Vec::new();
    pc_js::walk(pattern, &mut |n| {
        if matches!(
            n.kind(),
            "identifier" | "shorthand_property_identifier_pattern"
        ) {
            names.push(n);
        }
    });
    names
}

/// The names `const pattern = require(..)` binds, and what each stands for.
fn destructured<'t>(file: &SourceFile, pattern: Node<'t>) -> Vec<(Node<'t>, Pick)> {
    let whole = |node| {
        pattern_names(node)
            .into_iter()
            .map(|n| (n, Pick::Namespace))
    };
    if pattern.kind() != "object_pattern" {
        return whole(pattern).collect();
    }
    let mut names = Vec::new();
    for part in named(pattern) {
        match part.kind() {
            "shorthand_property_identifier_pattern" => {
                names.push((part, member_pick(file.text(part).to_owned())));
            }
            "object_assignment_pattern" => {
                if let Some(left) = field(part, "left") {
                    names.push((left, member_pick(file.text(left).to_owned())));
                }
            }
            "pair_pattern" => {
                let (Some(key), Some(value)) = (field(part, "key"), field(part, "value")) else {
                    continue;
                };
                // A computed key could be any member.
                let pick = if key.kind() == "computed_property_name" {
                    Pick::Namespace
                } else {
                    member_pick(plain(file, key))
                };
                names.extend(pattern_names(value).into_iter().map(|n| (n, pick.clone())));
            }
            // What is left over is read by member, like the module itself.
            _ => names.extend(whole(part)),
        }
    }
    names
}

pub(crate) fn bindings(file: &SourceFile) -> Bindings {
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
                let clause = named(node)
                    .into_iter()
                    .find(|c| c.kind() == "import_require_clause");
                let source =
                    field(node, "source").or_else(|| clause.and_then(|c| named(c).last().copied()));
                if let Some(spec) = source.and_then(|s| pc_js::string_value(file, s)) {
                    for (name, pick) in imported(file, node) {
                        add(name, Bound::Import(spec.clone(), pick));
                    }
                }
            }
            "variable_declarator" => {
                if let Some(pattern) = field(node, "name") {
                    match field(node, "value").and_then(|v| loaded(file, v)) {
                        Some((spec, member)) => {
                            let names = match member {
                                Some(member) => pattern_names(pattern)
                                    .into_iter()
                                    .map(|n| (n, member_pick(member.clone())))
                                    .collect(),
                                None if pattern.kind() == "identifier" => {
                                    vec![(pattern, Pick::Namespace)]
                                }
                                None => destructured(file, pattern),
                            };
                            for (name, pick) in names {
                                add(name, Bound::Import(spec.clone(), pick));
                            }
                        }
                        None => {
                            for name in pattern_names(pattern) {
                                add(name, here());
                            }
                        }
                    }
                }
            }
            "function_declaration"
            | "generator_function_declaration"
            | "class_declaration"
            | "abstract_class_declaration"
            | "enum_declaration"
            | "internal_module" => {
                if let Some(name) = field(node, "name") {
                    add(name, here());
                }
            }
            // TypeScript's `import b = ns.b`.
            "import_alias" => {
                if let Some(name) = named(node).first() {
                    add(*name, here());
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
