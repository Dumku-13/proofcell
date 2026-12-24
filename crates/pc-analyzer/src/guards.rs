//! What hangs on a condition: whether it is to hold for a request to be served, and whether
//! it opens something closed (401 or 403), of which nothing may be told.

use crate::examples::Reader;
use crate::interp::{field, is_function_kind, named, unwrap_expr};
use regex::Regex;
use std::cell::Cell;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::LazyLock;
use tree_sitter::Node;

/// Functions with more syntax nodes than this are not read for examples.
const MAX_NODES: usize = 200_000;
/// Longer statements are not searched for a refusal.
const MAX_STATEMENT: usize = 2_000;
/// Names an outcome is followed through, and blocks within blocks.
const DEPTH: u32 = 6;

/// Work left for the examples of one endpoint, shared by all that looks for them.
pub(crate) struct Steps(Cell<usize>);

impl Steps {
    pub fn new(steps: usize) -> Self {
        Self(Cell::new(steps))
    }

    pub fn left(&self) -> usize {
        self.0.get()
    }

    /// Takes `cost` off what is left; false once nothing is.
    pub fn spend(&self, cost: usize) -> bool {
        self.0.set(self.0.get().saturating_sub(cost));
        self.0.get() > 0
    }
}

/// One function as it is written, to look around in.
#[derive(Default)]
pub(crate) struct Code<'a> {
    function: Option<Node<'a>>,
    /// Climbing with `Node::parent` starts at the root of the file each time.
    parents: HashMap<usize, Node<'a>>,
    /// Where each name stands.
    uses: HashMap<&'a str, Vec<Node<'a>>>,
    /// Where something is answered with 401 or 403, or in words like it.
    denials: Vec<usize>,
    too_large: bool,
    /// The outcome of the whole function opens something closed where it is called.
    pub guarded: bool,
}

impl<'a> Code<'a> {
    pub fn guarded(guarded: bool) -> Self {
        Self {
            guarded,
            ..Self::default()
        }
    }

    /// Reads `function`, and returns the nodes of its body in the order of the source.
    pub fn read(&mut self, function: Node<'a>, body: Node<'a>, source: &'a str) -> Vec<Node<'a>> {
        self.function = Some(function);
        self.parents.insert(body.id(), function);
        let mut nodes = Vec::new();
        let mut stack = vec![body];
        while let Some(node) = stack.pop() {
            nodes.push(node);
            let from = stack.len();
            stack.extend(node.named_children(&mut node.walk()));
            stack[from..].reverse();
            if nodes.len() > MAX_NODES {
                continue;
            }
            for child in &stack[from..] {
                self.parents.insert(child.id(), node);
            }
            if matches!(node.kind(), "identifier" | "shorthand_property_identifier") {
                let name = source.get(node.byte_range()).unwrap_or_default();
                self.uses.entry(name).or_default().push(node);
            }
        }
        self.too_large = nodes.len() > MAX_NODES;
        if !self.too_large {
            self.denials = denials(source.get(body.byte_range()).unwrap_or_default())
                .map(|at| at + body.start_byte())
                .collect();
        }
        nodes
    }

    pub fn is_readable(&self) -> bool {
        !self.too_large && !self.guarded
    }

    pub fn parent(&self, node: Node<'a>) -> Option<Node<'a>> {
        let known = self.parents.get(&node.id()).copied();
        known.or_else(|| if self.too_large { node.parent() } else { None })
    }

    fn denies(&self, range: Range<usize>) -> bool {
        let from = self.denials.partition_point(|at| *at < range.start);
        self.denials.get(from).is_some_and(|at| *at < range.end)
    }

    /// From `at` to the end of the function.
    fn rest(&self, at: usize) -> Range<usize> {
        at..self.function.map_or(at, |f| f.end_byte())
    }
}

fn denials(text: &str) -> impl Iterator<Item = usize> {
    static DENIAL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)\b40[13]\b|unauthori[sz]ed|unauthenticated|forbidden|\bden(?:y|ied)|redirect\([^)\n]{0,80}\b(?:log|sign)-?in\b",
        )
        .expect("a valid pattern")
    });
    DENIAL.find_iter(text).map(|m| m.start())
}

impl<'a> Reader<'_, 'a> {
    /// Whether the outcome of `node` decides over a 401 or a 403. When in doubt it does.
    pub fn guards(&self, node: Node<'a>) -> bool {
        self.guards_within(node, false, DEPTH)
    }

    /// `kept`: the outcome is a field of the value that is being followed.
    fn guards_within(&self, node: Node<'a>, mut kept: bool, depth: u32) -> bool {
        let Some(depth) = depth.checked_sub(1) else {
            return true;
        };
        let code = self.code;
        let is = |parent: Node<'a>, name: &str, node: Node<'a>| field(parent, name) == Some(node);
        let mut node = node;
        while let Some(parent) = code.parent(node) {
            if !self.steps.spend(1) {
                return true;
            }
            if is_function_kind(parent.kind()) {
                if Some(parent) == code.function {
                    return code.guarded;
                }
                // `const ok = () => ..` and `function ok() { return .. }`
                if let Some(name) = field(parent, "name") {
                    return self.name_guards(name, kept, depth);
                }
                node = parent;
                continue;
            }
            match parent.kind() {
                "if_statement" => {
                    return is(parent, "condition", node) && self.branches_guard(parent, depth);
                }
                "ternary_expression" if is(parent, "condition", node) => {
                    if code.denies(node.end_byte()..parent.end_byte()) {
                        return true;
                    }
                }
                "binary_expression" if is(parent, "left", node) => {
                    let op = field(parent, "operator").map_or("", |op| op.kind());
                    if matches!(op, "&&" | "||" | "??")
                        && code.denies(node.end_byte()..parent.end_byte())
                    {
                        return true;
                    }
                }
                "switch_statement" => return code.denies(code.rest(parent.start_byte())),
                "variable_declarator" => {
                    let Some(name) = field(parent, "name") else {
                        return false;
                    };
                    if name.kind() == "identifier" {
                        return self.name_guards(name, kept, depth);
                    }
                    let parts = named(name).into_iter().take(20);
                    let mut names = parts.filter_map(|part| match part.kind() {
                        "pair_pattern" => field(part, "value"),
                        "object_assignment_pattern" => field(part, "left"),
                        _ => Some(part),
                    });
                    return names.any(|name| self.name_guards(name, true, depth));
                }
                "assignment_expression" if is(parent, "right", node) => {
                    if let Some(name) = field(parent, "left").filter(|l| l.kind() == "identifier")
                        && self.name_guards(name, kept, depth)
                    {
                        return true;
                    }
                }
                "return_statement" => {
                    let mut function = parent;
                    while !is_function_kind(function.kind()) {
                        match code.parent(function) {
                            Some(parent) if self.steps.spend(1) => function = parent,
                            _ => return true,
                        }
                    }
                    if Some(function) == code.function {
                        return code.guarded;
                    }
                    if let Some(name) = field(function, "name") {
                        return self.name_guards(name, kept, depth);
                    }
                    node = function;
                    continue;
                }
                "object" | "array" => kept = true,
                "expression_statement" | "statement_block" => return false,
                _ => {}
            }
            node = parent;
        }
        false
    }

    /// Whether something closed hangs on what is kept under a name.
    fn name_guards(&self, name: Node<'a>, kept: bool, depth: u32) -> bool {
        let uses = self.code.uses.get(self.text(name));
        uses.into_iter().flatten().any(|used| {
            if !self.steps.spend(1) {
                return true;
            }
            let Some(parent) = self.code.parent(*used) else {
                return false;
            };
            // Where it gets its value, and what is asked of a record that was found.
            let other = match parent.kind() {
                "variable_declarator" => field(parent, "name") == Some(*used),
                "assignment_expression" => field(parent, "left") == Some(*used),
                "member_expression" => {
                    let member = field(parent, "property").map_or("", |p| self.text(p));
                    !kept && !matches!(member, "length" | "size")
                }
                kind => is_function_kind(kind),
            };
            !other && self.guards_within(*used, false, depth)
        })
    }

    fn branches_guard(&self, statement: Node<'a>, depth: u32) -> bool {
        let Some(then) = field(statement, "consequence") else {
            return false;
        };
        let end = statement.end_byte();
        if self.code.denies(then.start_byte()..end) {
            return true;
        }
        if self.refuses(then) {
            return false;
        }
        static LEAVES: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"\breturn\b|\bnext\(").expect("a valid pattern"));
        let text = self.text(then);
        if !self.steps.spend(text.len() / 64 + 1) {
            return true;
        }
        if LEAVES.is_match(text) && self.code.denies(self.code.rest(end)) {
            return true;
        }
        // `if (..) ok = true;`
        let statements = match then.kind() {
            "statement_block" => self.children(then),
            _ => vec![then],
        };
        statements.into_iter().any(|s| {
            let set = named(s).first().copied();
            let name = set
                .filter(|a| a.kind() == "assignment_expression")
                .and_then(|a| field(a, "left"))
                .filter(|l| l.kind() == "identifier");
            name.is_some_and(|name| self.name_guards(name, false, depth))
        })
    }

    /// Whether `node`, a part of a condition, is to hold for a request to be served, and
    /// whether the other outcome is refused. `None` if the source does not say.
    pub fn wanted(&self, node: Node<'a>) -> Option<(bool, bool)> {
        match self.decision(node, true, DEPTH) {
            Ok(decided) => decided,
            Err(holds) => holds.then_some((true, false)),
        }
    }

    /// What an `if` makes of `node`, or else whether `node` is taken as it is or turned.
    fn decision(
        &self,
        node: Node<'a>,
        mut holds: bool,
        depth: u32,
    ) -> Result<Option<(bool, bool)>, bool> {
        let Some(depth) = depth.checked_sub(1) else {
            return Err(holds);
        };
        let mut node = node;
        while let Some(parent) = self.code.parent(node) {
            if !self.steps.spend(1) {
                return Ok(None);
            }
            match parent.kind() {
                "parenthesized_expression" => {}
                "unary_expression" if self.text(parent).starts_with('!') => holds = !holds,
                "binary_expression"
                    if field(parent, "operator")
                        .is_some_and(|op| matches!(op.kind(), "&&" | "||")) => {}
                "if_statement" if field(parent, "condition") == Some(node) => {
                    let Some(then) = field(parent, "consequence") else {
                        return Err(holds);
                    };
                    return Ok(if self.refuses(then) {
                        Some((!holds, true))
                    } else if holds {
                        let other = field(parent, "alternative");
                        Some((true, other.is_some_and(|other| self.refuses(other))))
                    } else {
                        // `if (x !== 'a') return ..` goes on with `a`.
                        let text = self.text(then);
                        (self.steps.spend(text.len() / 64 + 1) && text.contains("return"))
                            .then_some((true, false))
                    });
                }
                // `const ok = ..; if (!ok) return ..`
                "variable_declarator" => {
                    let name = field(parent, "name").filter(|n| n.kind() == "identifier");
                    let uses = name.and_then(|name| self.code.uses.get(self.text(name)));
                    let mut uses = uses
                        .into_iter()
                        .flatten()
                        .filter(|used| Some(**used) != name);
                    return uses
                        .find_map(|used| self.decision(*used, holds, depth).ok())
                        .ok_or(holds);
                }
                _ => break,
            }
            node = parent;
        }
        Err(holds)
    }

    /// Whether code always ends in an answer that is an error, as far as its own statements
    /// say: `if (!number) return 400; pay();` does not.
    pub fn refuses(&self, node: Node<'a>) -> bool {
        self.refuses_within(node, DEPTH)
    }

    fn refuses_within(&self, node: Node<'a>, depth: u32) -> bool {
        let Some(depth) = depth.checked_sub(1) else {
            return false;
        };
        if !self.steps.spend(1) {
            return false;
        }
        match node.kind() {
            "statement_block" | "else_clause" => {
                let mut statements = self.children(node).into_iter();
                statements.any(|s| self.refuses_within(s, depth))
            }
            "if_statement" => ["consequence", "alternative"]
                .iter()
                .all(|side| field(node, side).is_some_and(|b| self.refuses_within(b, depth))),
            "try_statement" => field(node, "body").is_some_and(|b| self.refuses_within(b, depth)),
            "return_statement" | "throw_statement" | "expression_statement" => {
                let text = self.text(node);
                // What a callback does is not what this statement does.
                let ends = ["=>", "function"].iter().filter_map(|f| text.find(f)).min();
                let text = &text[..ends.unwrap_or(text.len())];
                text.len() <= MAX_STATEMENT
                    && self.steps.spend(text.len() / 64 + 1)
                    && is_refusal(text)
            }
            _ => false,
        }
    }

    /// The values that a `switch` has a case for, without those it refuses. None at all if
    /// the others get a 401 or a 403.
    pub fn accepted_cases(&self, statement: Node<'a>) -> Vec<Node<'a>> {
        let code = self.code;
        let Some(body) = field(statement, "body") else {
            return Vec::new();
        };
        let cases = self.children(body);
        // Each with its own statements, or those it falls through to.
        let mut accepted = Vec::new();
        let (mut then, mut denied): (Vec<Node<'a>>, bool) = (Vec::new(), false);
        let mut leaves = false;
        for case in cases.into_iter().rev() {
            let value = field(case, "value");
            let own: Vec<Node<'a>> = self
                .children(case)
                .into_iter()
                .filter(|s| Some(*s) != value)
                .collect();
            if !own.is_empty() {
                let from = value.map_or(case.start_byte(), |v| v.end_byte());
                denied = code.denies(from..case.end_byte());
                let text = self.text(case);
                leaves |= self.steps.spend(text.len() / 64 + 1)
                    && (text.contains("return") || text.contains("next("));
                then = own;
            }
            match value {
                None if denied => return Vec::new(),
                None => {}
                Some(value) if !denied && !then.iter().any(|s| self.refuses(*s)) => {
                    accepted.push(value);
                }
                Some(_) => {}
            }
        }
        if leaves && code.denies(code.rest(statement.end_byte())) {
            return Vec::new();
        }
        accepted.reverse();
        accepted
    }

    /// The parts of a node, unless there are more than may still be looked at.
    pub fn children(&self, node: Node<'a>) -> Vec<Node<'a>> {
        if self.steps.spend(node.named_child_count() / 16 + 1) {
            named(node)
        } else {
            Vec::new()
        }
    }

    /// Whether `node` is being written to: `table[key] = ..`
    pub fn is_written(&self, node: Node<'a>) -> bool {
        self.code.parent(node).is_some_and(|p| {
            p.kind() == "assignment_expression" && field(p, "left").map(unwrap_expr) == Some(node)
        })
    }
}

/// Whether a statement answers with an error.
fn is_refusal(text: &str) -> bool {
    static REFUSAL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)\b(status|sendStatus|writeHead|code)\(\s*[45]\d\d|\bstatusCode\s*=\s*[45]\d\d|\bthrow\b|\bnext\(\s*[^\s)]|\breject\(",
        )
        .expect("a valid pattern")
    });
    REFUSAL.is_match(text)
}
