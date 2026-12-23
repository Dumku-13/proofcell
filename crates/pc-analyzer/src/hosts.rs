//! Which outside servers a file talks to: addresses that reach a request function, directly
//! or through a name. A link in a page or a message is not a service.

use crate::interp::{field, named};
use pc_js::SourceFile;
use std::collections::BTreeSet;
use tree_sitter::Node;

#[derive(Default)]
pub(crate) struct Hosts {
    /// Written where they are requested.
    pub direct: BTreeSet<String>,
    /// `(name, host)`: an address kept under a name, which may be requested elsewhere.
    pub named: BTreeSet<(String, String)>,
    /// Every name handed to a request function.
    pub requested: BTreeSet<String>,
}

/// Packages whose functions send requests.
const CLIENTS: [&str; 17] = [
    "axios",
    "got",
    "node-fetch",
    "cross-fetch",
    "isomorphic-fetch",
    "request",
    "request-promise",
    "request-promise-native",
    "superagent",
    "needle",
    "undici",
    "ky",
    "ofetch",
    "phin",
    "ws",
    "http",
    "https",
];
const GLOBALS: [&str; 5] = ["fetch", "$fetch", "axios", "WebSocket", "EventSource"];
/// How far up from an address the name it is kept under is looked for.
const MAX_CLIMB: usize = 8;

fn client_package(spec: &str) -> bool {
    CLIENTS.contains(&spec.strip_prefix("node:").unwrap_or(spec))
}

/// The package `require('…')` loads.
fn required(file: &SourceFile, node: Node<'_>) -> Option<String> {
    let node = crate::interp::unwrap_expr(node);
    let is_require = node.kind() == "call_expression"
        && field(node, "function").is_some_and(|f| file.text(f) == "require");
    let arg = field(node, "arguments").and_then(|a| named(a).first().copied())?;
    is_require.then(|| pc_js::string_value(file, arg))?
}

/// The local names a binding pattern or import clause introduces.
fn bound<'a>(file: &'a SourceFile, node: Node<'_>, names: &mut BTreeSet<&'a str>) {
    pc_js::walk(node, &mut |n| {
        if matches!(
            n.kind(),
            "identifier" | "shorthand_property_identifier_pattern"
        ) {
            names.insert(file.text(n));
        }
    });
}

/// Names that stand for a request library or a client made with one.
fn clients<'a>(file: &'a SourceFile, nodes: &[Node<'_>]) -> BTreeSet<&'a str> {
    let mut names: BTreeSet<&str> = GLOBALS.into_iter().collect();
    for node in nodes {
        match node.kind() {
            "import_statement" => {
                let from = field(*node, "source").and_then(|s| pc_js::string_value(file, s));
                if from.is_some_and(|f| client_package(&f)) {
                    let clause = named(*node)
                        .into_iter()
                        .find(|c| c.kind() == "import_clause");
                    if let Some(clause) = clause {
                        bound(file, clause, &mut names);
                    }
                }
            }
            "variable_declarator" => {
                let (Some(name), Some(value)) = (field(*node, "name"), field(*node, "value"))
                else {
                    continue;
                };
                // `const api = axios.create(…)` is a client too.
                let made = field(value, "function")
                    .filter(|f| {
                        field(*f, "property").is_some_and(|p| {
                            matches!(file.text(p), "create" | "extend" | "defaults")
                        })
                    })
                    .and_then(|f| field(f, "object"))
                    .is_some_and(|o| names.contains(file.text(o)));
                if made || required(file, value).is_some_and(|spec| client_package(&spec)) {
                    bound(file, name, &mut names);
                }
            }
            _ => {}
        }
    }
    names
}

/// A helper named for what it does: `downloadToFile`, `fetchUser`.
fn says_request(name: &str) -> bool {
    let name = name.to_lowercase();
    name.contains("fetch") || name.contains("download")
}

fn sends_requests(file: &SourceFile, callee: Node<'_>, clients: &BTreeSet<&str>) -> bool {
    let mut node = crate::interp::unwrap_expr(callee);
    let mut last = None;
    // `this.http.get`: any part of the chain may be the client.
    while node.kind() == "member_expression" {
        if let Some(property) = field(node, "property") {
            let property = file.text(property);
            if clients.contains(property) || (last.is_none() && says_request(property)) {
                return true;
            }
            last = Some(property);
        }
        let Some(object) = field(node, "object") else {
            return false;
        };
        node = crate::interp::unwrap_expr(object);
    }
    if node.kind() == "call_expression" {
        return required(file, node).is_some_and(|spec| client_package(&spec));
    }
    let name = file.text(node);
    node.kind() == "identifier"
        && (clients.contains(name) || (last.is_none() && says_request(name)))
}

/// The parts of the source that are handed to a request function, sorted and merged. A
/// function among the arguments is not one of them: what it sends back is not requested.
fn request_ranges(
    file: &SourceFile,
    nodes: &[Node<'_>],
    clients: &BTreeSet<&str>,
) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    for node in nodes {
        let callee = match node.kind() {
            "call_expression" => field(*node, "function"),
            "new_expression" => field(*node, "constructor"),
            _ => continue,
        };
        if !callee.is_some_and(|c| sends_requests(file, c, clients)) {
            continue;
        }
        for arg in field(*node, "arguments").map(named).unwrap_or_default() {
            if !crate::interp::is_function_kind(arg.kind()) {
                ranges.push((arg.start_byte(), arg.end_byte()));
            }
        }
    }
    ranges.sort_unstable();
    ranges.dedup_by(|next, kept| {
        let overlaps = next.0 <= kept.1;
        if overlaps {
            kept.1 = kept.1.max(next.1);
        }
        overlaps
    });
    ranges
}

fn inside(ranges: &[(usize, usize)], node: Node<'_>) -> bool {
    let at = ranges.partition_point(|r| r.0 <= node.start_byte());
    at > 0 && node.end_byte() <= ranges[at - 1].1
}

fn host_of(text: &str) -> Option<&str> {
    let inner = text.get(1..text.len().saturating_sub(1))?;
    let rest = inner
        .strip_prefix("http://")
        .or_else(|| inner.strip_prefix("https://"))
        .or_else(|| inner.strip_prefix("ws://"))
        .or_else(|| inner.strip_prefix("wss://"))?;
    let host = rest.split(['/', '?', '#', ':']).next().unwrap_or_default();
    let local = host == "127.0.0.1"
        || host == "0.0.0.0"
        || host.ends_with(".local")
        || host.starts_with("www.w3");
    (host.contains('.') && !host.contains('$') && !local).then_some(host)
}

/// The name the value at `node` is kept under: a variable, a property, a default.
fn kept_as<'a>(file: &'a SourceFile, mut node: Node<'_>) -> Option<&'a str> {
    for _ in 0..MAX_CLIMB {
        let parent = node.parent()?;
        let target = match parent.kind() {
            "variable_declarator" | "public_field_definition" => field(parent, "name"),
            "field_definition" => field(parent, "property"),
            "pair" => field(parent, "key"),
            "assignment_expression" | "assignment_pattern" | "object_assignment_pattern" => {
                field(parent, "left")
            }
            "required_parameter" | "optional_parameter" => field(parent, "pattern"),
            "binary_expression"
            | "parenthesized_expression"
            | "ternary_expression"
            | "template_substitution"
            | "template_string"
            | "as_expression"
            | "satisfies_expression"
            | "non_null_expression"
            | "array" => {
                node = parent;
                continue;
            }
            _ => None,
        }?;
        let target = field(target, "property").unwrap_or(target);
        return Some(file.text(target).trim_matches(['"', '\'']));
    }
    None
}

pub(crate) fn hosts(file: &SourceFile, nodes: &[Node<'_>]) -> Hosts {
    let clients = clients(file, nodes);
    let ranges = request_ranges(file, nodes, &clients);
    let mut found = Hosts::default();
    for node in nodes {
        match node.kind() {
            "identifier" | "property_identifier" | "shorthand_property_identifier"
                if inside(&ranges, *node) =>
            {
                found.requested.insert(file.text(*node).to_owned());
            }
            "string" | "template_string" => {
                let Some(host) = host_of(file.text(*node)) else {
                    continue;
                };
                if inside(&ranges, *node) {
                    found.direct.insert(host.to_owned());
                } else if let Some(name) = kept_as(file, *node) {
                    found.named.insert((name.to_owned(), host.to_owned()));
                }
            }
            _ => {}
        }
    }
    found
}
