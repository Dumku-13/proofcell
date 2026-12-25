//! What registers a route or a guard and was never run: in a class, in a function that
//! nothing calls, past the limits. It is not listed, and that has to be said.

use super::calls::METHODS;
use super::interp::Interp;
use super::routes::HARMLESS;
use super::syntax::{Args, children, field, last_name, string_value, walk};
use std::collections::HashSet;
use tree_sitter::Node;

const MAX_GAPS: usize = 20;

pub(crate) fn unrun(interp: &mut Interp<'_>) {
    let files = interp.files;
    for (file, source) in files.iter().enumerate() {
        if super::files::is_test_file(&source.path) {
            continue;
        }
        let mut found: Vec<(Node<'_>, bool)> = Vec::new();
        // Kept on the way down, as asking for a parent is slow in very deep source.
        let mut by_hands = HashSet::new();
        let mut decorators = HashSet::new();
        walk(source.root(), &mut |node| {
            if node.kind() == "decorator" {
                decorators.extend(children(node).first().map(|c| c.id()));
            }
            if node.kind() == "if_statement" {
                let test = field(node, "condition").map_or("", |c| source.text(c));
                if test.contains("__name__") && test.contains("__main__") {
                    return false;
                }
            }
            if node.kind() != "call" {
                return true;
            }
            let Some(function) = field(node, "function") else {
                return true;
            };
            // `app.get("/x")(handler)` and `app.middleware("http")(check)`.
            if function.kind() == "call" {
                by_hands.insert(function.id());
            }
            let by_hand = by_hands.contains(&node.id());
            let decorator = decorators.contains(&node.id());
            if function.kind() != "attribute" {
                return true;
            }
            let method = field(function, "attribute").map_or("", |a| source.text(a));
            let args = Args::of(source, node);
            let is_path = args
                .get(0, "path")
                .is_some_and(|p| match string_value(source, p) {
                    Some(text) => text.is_empty() || text.starts_with('/'),
                    None => matches!(p.kind(), "identifier" | "attribute" | "string"),
                });
            let route = (METHODS.contains(&method) || matches!(method, "api_route" | "route"))
                && (decorator || by_hand)
                && is_path;
            let guard = match method {
                "add_middleware" => args
                    .get(0, "middleware_class")
                    .is_none_or(|c| !HARMLESS.contains(&last_name(source, c))),
                "middleware" => decorator || by_hand,
                _ => false,
            };
            let registers = matches!(method, "include_router" | "add_api_route");
            if route || guard || registers {
                found.push((node, guard));
            }
            true
        });
        for (node, guard) in found {
            if interp.registered.contains(&(file, node.id())) {
                continue;
            }
            interp.incomplete |= guard;
            if interp.gaps.len() < MAX_GAPS {
                let place = interp.place(file, node);
                let what = if guard {
                    "middleware added here is not followed: it may turn callers away"
                } else {
                    "what is registered here is not followed (in a class, in a function that \
                     nothing calls, or on something that cannot be read), so it is not listed"
                };
                interp.gaps.insert(format!("{place}: {what}"));
            }
        }
    }
}
