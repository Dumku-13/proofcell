//! Example values for inputs: from `Literal`, enums, defaults, bounds and `examples=`.
//! Never a secret, and nothing that opens a door of an endpoint closed to some.

use super::interp::{Interp, Val, Written};
use super::syntax::{Args, children, field, last_name, string_value, unwrapped, walk};
use super::types::{Kind, Scalar};
use crate::examples::is_plain;
use crate::secrets::is_secret_name;
use pc_js::SourceFile;
use std::collections::HashSet;
use tree_sitter::Node;

const MAX_EXAMPLES: usize = 5;

/// How sure it is that a value is accepted; the surest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Rank {
    /// Written as an example of this input.
    Given,
    /// Anything else is refused.
    Listed,
    Default,
    /// Inside the bounds that are checked.
    Bounded,
    /// Only the kind of value is known.
    Kind,
}

#[derive(Debug, Clone)]
pub(crate) struct Example {
    pub rank: Rank,
    pub text: String,
}

fn shape(kind: Scalar) -> Option<&'static str> {
    Some(match kind {
        Scalar::Int | Scalar::Float => "1",
        Scalar::Bool => "true",
        Scalar::Uuid => "3f2504e0-4f89-41d3-9a0c-0305e82c3301",
        Scalar::Email => "user@example.com",
        Scalar::Url => "https://example.com/",
        Scalar::Date => "2024-01-01",
        Scalar::DateTime => "2024-01-01T00:00:00Z",
        Scalar::Str | Scalar::Other => return None,
    })
}

/// The values of one input. `default` is what is written after `=`; `calls` are the
/// `Query(...)`, `Field(...)` and the like that describe it.
pub(crate) fn examples<'a>(
    interp: &mut Interp<'a>,
    kind: &Kind<'a>,
    default: Option<(Node<'a>, usize)>,
    calls: &[Written<'a>],
) -> Vec<Example> {
    let mut found = Vec::new();
    let mut add = |rank, text: String| {
        found.push(Example { rank, text });
    };
    let mut bounds: (Option<i64>, Option<i64>) = (None, None);
    let mut defaults: Vec<(Node<'a>, usize)> = default.into_iter().collect();
    for call in calls {
        let args = Args::of(&interp.files[call.file], call.node);
        let number = |name: &str| {
            let text = interp.literal(args.named(name)?, call.file)?;
            text.parse::<i64>().ok()
        };
        bounds.0 = bounds
            .0
            .max(number("ge").or_else(|| number("gt").map(|n| n.saturating_add(1))));
        let upper = number("le").or_else(|| number("lt").map(|n| n.saturating_sub(1)));
        bounds.1 = match (bounds.1, upper) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        let mut given: Vec<Node<'a>> = args.named("example").into_iter().collect();
        if let Some(list) = args.named("examples")
            && list.kind() == "list"
        {
            given.extend(children(list));
        }
        for value in given {
            if let Some(text) = interp.literal(value, call.file) {
                add(Rank::Given, text);
            }
        }
        // `Query("a")`: the first argument is the default.
        if let Some(value) = args.get(0, "default") {
            defaults.push((value, call.file));
        }
    }
    if let Kind::Choices(values) = kind {
        for value in values {
            add(Rank::Listed, value.clone());
        }
    }
    for (node, file) in defaults {
        // Not a `Query(...)` call, `None` or `...`.
        if let Some(text) = interp.literal(node, file) {
            add(Rank::Default, text);
        } else if let Kind::Choices(_) = kind
            && node.kind() == "attribute"
        {
            let mut ctx = super::interp::Ctx::module(file);
            if let Val::Str(text) = interp.read_value(node, &mut ctx) {
                add(Rank::Default, text.to_string());
            }
        }
    }
    if let Kind::Scalar(scalar) = kind {
        let numeric = matches!(scalar, Scalar::Int | Scalar::Float);
        let value = match bounds {
            (Some(low), _) if numeric && low > 1 => Some((Rank::Bounded, low.to_string())),
            (_, Some(high)) if numeric && high < 1 => Some((Rank::Bounded, high.to_string())),
            _ => shape(*scalar).map(|s| (Rank::Kind, s.to_owned())),
        };
        if let Some((rank, text)) = value {
            add(rank, text);
        }
    }
    found
}

/// What of `found` is told. An endpoint that refuses some callers is `closed`: the value it
/// compares with can stand anywhere in the project, or be put together while running, so
/// only the shape of a value is told, and never of a yes-or-no, where either one may be it.
pub(crate) fn told(
    name: &str,
    mut found: Vec<Example>,
    closed: bool,
    secrets: &HashSet<String>,
) -> Vec<String> {
    if is_secret_name(name) {
        return Vec::new();
    }
    found.retain(|e| {
        let shape = e.rank == Rank::Kind;
        is_plain(&e.text)
            && (shape || !secrets.contains(&e.text))
            && (!closed || (shape && e.text != "true"))
    });
    found.sort_by_key(|e| e.rank);
    let mut out: Vec<String> = Vec::new();
    for Example { text, .. } in found {
        if out.len() < MAX_EXAMPLES && !out.contains(&text) {
            out.push(text);
        }
    }
    out
}

/// Every string the source writes under the name of a secret.
pub(crate) fn secret_values(files: &[SourceFile]) -> HashSet<String> {
    let mut values = HashSet::new();
    for file in files {
        walk(file.root(), &mut |node| {
            let (name, value) = match node.kind() {
                "assignment" => (field(node, "left"), field(node, "right")),
                "keyword_argument" | "default_parameter" | "typed_default_parameter" => {
                    (field(node, "name"), field(node, "value"))
                }
                "pair" => (field(node, "key"), field(node, "value")),
                _ => return true,
            };
            let (Some(name), Some(value)) = (name, value) else {
                return true;
            };
            let name = string_value(file, name).unwrap_or_else(|| last_name(file, name).to_owned());
            if !name.is_empty() && is_secret_name(&name) {
                gather(file, value, &mut values, 0);
            }
            true
        });
    }
    values
}

fn gather(file: &SourceFile, node: Node<'_>, into: &mut HashSet<String>, depth: usize) {
    let node = unwrapped(node);
    if depth > 4 || into.len() > 1_000 {
        return;
    }
    if let Some(text) = string_value(file, node) {
        into.insert(text);
        return;
    }
    // `os.getenv("KEY", "fallback")`: the fallback is the secret.
    let inside = match node.kind() {
        "call" => field(node, "arguments").map(children),
        "list" | "tuple" | "set" | "boolean_operator" | "conditional_expression" => {
            Some(children(node))
        }
        _ => None,
    };
    for part in inside.unwrap_or_default() {
        gather(file, part, into, depth + 1);
    }
}
