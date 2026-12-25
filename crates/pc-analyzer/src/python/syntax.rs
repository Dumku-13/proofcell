//! Small readers of Python syntax.

use pc_js::SourceFile;
use tree_sitter::Node;

pub(crate) fn field<'a>(node: Node<'a>, name: &str) -> Option<Node<'a>> {
    node.child_by_field_name(name)
}

/// The named children, comments left out.
pub(crate) fn children<'a>(node: Node<'a>) -> Vec<Node<'a>> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor)
        .filter(|c| c.kind() != "comment")
        .collect()
}

/// The text of a string literal without its quotes; `None` for an f-string with
/// something put into it, or with escapes that would need decoding.
pub(crate) fn string_value(file: &SourceFile, mut node: Node<'_>) -> Option<String> {
    // In a loop: a file can hold more parentheses than the stack holds calls.
    while node.kind() == "parenthesized_expression" {
        node = *children(node).first()?;
    }
    match node.kind() {
        "string" => {
            let mut text = String::new();
            for part in children(node) {
                match part.kind() {
                    "string_start" | "string_end" => {}
                    "string_content" => {
                        // Escapes are children of the content.
                        if part.named_child_count() > 0 {
                            return None;
                        }
                        text.push_str(file.text(part));
                    }
                    _ => return None,
                }
            }
            Some(text)
        }
        "concatenated_string" => children(node)
            .into_iter()
            .map(|c| string_value(file, c))
            .collect(),
        _ => None,
    }
}

/// Parentheses and `await` change nothing about what is meant.
pub(crate) fn unwrapped(mut node: Node<'_>) -> Node<'_> {
    loop {
        let inner = match node.kind() {
            "parenthesized_expression" | "await" => children(node).first().copied(),
            // What stands for an annotation.
            "type" => children(node).first().copied(),
            _ => None,
        };
        match inner {
            Some(inner) => node = inner,
            None => return node,
        }
    }
}

/// The last part of a dotted name: `status.HTTP_401` is `HTTP_401`.
pub(crate) fn last_name<'a>(file: &'a SourceFile, node: Node<'_>) -> &'a str {
    let mut node = unwrapped(node);
    // `f()()`: the name of what is called first. In a loop, as above.
    while node.kind() == "call" {
        let Some(function) = field(node, "function") else {
            return "";
        };
        node = unwrapped(function);
    }
    match node.kind() {
        "attribute" => field(node, "attribute").map_or("", |a| file.text(a)),
        "identifier" | "dotted_name" => file.text(node).rsplit('.').next().unwrap_or_default(),
        _ => "",
    }
}

/// The arguments of a call: the positional ones and the named ones.
#[derive(Default, Clone)]
pub(crate) struct Args<'a> {
    pub positional: Vec<Node<'a>>,
    pub named: Vec<(&'a str, Node<'a>)>,
    /// Whether `**something` is among them, which may hold any argument.
    pub splat: bool,
}

impl<'a> Args<'a> {
    pub fn of(file: &'a SourceFile, call: Node<'a>) -> Self {
        let mut args = Self::default();
        let Some(list) = field(call, "arguments") else {
            return args;
        };
        // `f(x for x in y)` has no argument list.
        if list.kind() != "argument_list" {
            args.positional.push(list);
            return args;
        }
        for arg in children(list) {
            match arg.kind() {
                "keyword_argument" => {
                    if let (Some(name), Some(value)) = (field(arg, "name"), field(arg, "value")) {
                        args.named.push((file.text(name), value));
                    }
                }
                "list_splat" => {}
                "dictionary_splat" => args.splat = true,
                _ => args.positional.push(arg),
            }
        }
        args
    }

    pub fn named(&self, name: &str) -> Option<Node<'a>> {
        self.named.iter().find(|(n, _)| *n == name).map(|(_, v)| *v)
    }

    /// The argument at `position`, or the one with this name.
    pub fn get(&self, position: usize, name: &str) -> Option<Node<'a>> {
        self.named(name)
            .or_else(|| self.positional.get(position).copied())
    }
}

/// Calls `visit` on every node under `node`, itself first, until it says not to go on.
pub(crate) fn walk<'a>(node: Node<'a>, visit: &mut dyn FnMut(Node<'a>) -> bool) {
    let mut todo = vec![node];
    while let Some(node) = todo.pop() {
        if !visit(node) {
            continue;
        }
        let mut cursor = node.walk();
        let inside: Vec<_> = node.named_children(&mut cursor).collect();
        todo.extend(inside.into_iter().rev());
    }
}
