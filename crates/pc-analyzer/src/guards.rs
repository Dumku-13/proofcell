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
    /// What becomes of the outcome of the whole function where it is called.
    outcome: Fate,
    /// What that outcome is to be there, and whether the other is refused, if it is seen.
    decided: Option<(bool, bool)>,
}

impl<'a> Code<'a> {
    pub fn called(outcome: Fate, decided: Option<(bool, bool)>) -> Self {
        Self {
            outcome,
            decided,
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
        !self.too_large && self.outcome != Fate::Opens
    }

    /// Whether a 401 or a 403 is answered anywhere. One too large to be read may do so.
    pub fn is_closed_to_some(&self) -> bool {
        self.too_large || !self.denials.is_empty()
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

/// What becomes of the outcome of a condition. The worst comes last.
#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub(crate) enum Fate {
    /// It was followed to its end, which is not a 401 or a 403.
    #[default]
    Ended,
    /// It goes where it is not followed.
    Lost,
    /// It is noted on something that others may ask: `req.isAdmin = ..`
    Noted,
    /// It decides over a 401 or a 403.
    Opens,
}

/// A fate, and the part of the source in which the outcome is no longer in question: after
/// `if (!ok) return ..;` it is the same for all that get there.
type Followed = (Fate, Range<usize>);

const fn no_longer(fate: Fate) -> Followed {
    (fate, 0..0)
}

/// What a name stands for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kept {
    Outcome,
    /// What was looked up: that it is there is the outcome, its fields are its own matter.
    Record,
    /// A function that returns the outcome, for each call another.
    Function,
}

impl<'a> Reader<'_, 'a> {
    /// What hangs on the outcome of `node`: never `Lost`. If it cannot be followed to its end
    /// in a function that answers 401 or 403 anywhere, it opens that.
    pub fn fate(&self, node: Node<'a>) -> Fate {
        let code = self.code;
        let fate = if node.kind() == "switch_statement" {
            self.fate_of_cases(node)
        } else {
            let (fate, _) = self.follow(node, Kept::Outcome, DEPTH);
            // Others than these throw instead of returning an outcome.
            let throws = matches!(
                self.method(node),
                "parse" | "parseAsync" | "validateAsync" | "validateSync"
            );
            if throws { fate.max(Fate::Lost) } else { fate }
        };
        match fate {
            Fate::Lost if code.denials.is_empty() => Fate::Ended,
            Fate::Lost => Fate::Opens,
            fate => fate,
        }
    }

    /// The cases of a `switch` were looked at by `accepted_cases`: what they do is seen, not
    /// what it leads to.
    fn fate_of_cases(&self, statement: Node<'a>) -> Fate {
        static NOTES: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"[\w\])]\.\w+\s*=[^=>]").expect("a valid pattern"));
        let text = self.text(statement);
        if !self.steps.spend(text.len() / 64 + 1) {
            Fate::Opens
        } else if NOTES.is_match(text) {
            Fate::Noted
        } else if self.code.denies(0..statement.start_byte())
            || self.code.denies(self.code.rest(statement.end_byte()))
        {
            Fate::Lost
        } else {
            Fate::Ended
        }
    }

    /// The name of the method that `node` calls.
    fn method(&self, node: Node<'a>) -> &'a str {
        let callee = (node.kind() == "call_expression")
            .then(|| field(node, "function"))
            .flatten();
        let property = callee.and_then(|callee| field(callee, "property"));
        property.map_or("", |p| self.text(p))
    }

    fn is_lookup(&self, node: Node<'a>) -> bool {
        node.kind() == "subscript_expression"
            || matches!(self.method(node), "find" | "filter" | "get")
    }

    fn follow(&self, node: Node<'a>, kept: Kept, depth: u32) -> Followed {
        let Some(depth) = depth.checked_sub(1) else {
            return no_longer(Fate::Opens);
        };
        let code = self.code;
        let is = |parent: Node<'a>, name: &str, node: Node<'a>| field(parent, name) == Some(node);
        let mut record = kept == Kept::Record || self.is_lookup(node);
        // Whether a condition made of it holds for one outcome only.
        let mut direct = true;
        let mut node = node;
        while let Some(parent) = code.parent(node) {
            if !self.steps.spend(1) {
                return no_longer(Fate::Opens);
            }
            if is_function_kind(parent.kind()) {
                if Some(parent) == code.function {
                    return no_longer(code.outcome);
                }
                // `const ok = () => ..` and `function ok() { return .. }`
                if let Some(name) = field(parent, "name") {
                    return self.follow_names(&[name], Kept::Function, depth);
                }
                (record, direct) = (false, false);
                node = parent;
                continue;
            }
            match parent.kind() {
                "parenthesized_expression"
                | "await_expression"
                | "non_null_expression"
                | "as_expression" => {}
                "if_statement" if is(parent, "condition", node) => {
                    return self.follow_branches(parent, direct, depth);
                }
                "ternary_expression" => {
                    if is(parent, "condition", node) {
                        if code.denies(node.end_byte()..parent.end_byte()) {
                            return no_longer(Fate::Opens);
                        }
                        record = false;
                    }
                    direct = false;
                }
                "binary_expression" => {
                    let op = field(parent, "operator").map_or("", |op| op.kind());
                    let left = is(parent, "left", node);
                    if left
                        && matches!(op, "&&" | "||" | "??")
                        && code.denies(node.end_byte()..parent.end_byte())
                    {
                        return no_longer(Fate::Opens);
                    }
                    let other = field(parent, if left { "right" } else { "left" });
                    let is_fixed = other.is_some_and(|other| {
                        matches!(self.text(other), "undefined" | "null" | "true" | "false")
                    });
                    direct &= op == "||" || (is_fixed && matches!(op.len(), 2 | 3) && op != "&&");
                    record &= matches!(op, "||" | "??");
                }
                "unary_expression" => {
                    direct &= self.text(parent).starts_with('!');
                    record = false;
                }
                "member_expression" => {
                    let member = field(parent, "property").map_or("", |p| self.text(p));
                    direct &= !record || matches!(member, "length" | "size");
                    record = false;
                }
                "call_expression" if is(parent, "arguments", node) => {
                    // It is told to who asked.
                    if matches!(
                        self.method(parent),
                        "json" | "jsonp" | "send" | "end" | "render"
                    ) {
                        return no_longer(Fate::Ended);
                    }
                    (record, direct) = (self.is_lookup(parent), false);
                }
                "call_expression" => record = false,
                "subscript_expression" => {
                    (record, direct) = (is(parent, "index", node), false);
                }
                "switch_statement" => {
                    let opens = code.denies(code.rest(parent.start_byte()));
                    return no_longer(if opens { Fate::Opens } else { Fate::Lost });
                }
                "variable_declarator" => {
                    let Some(name) = field(parent, "name") else {
                        return no_longer(Fate::Lost);
                    };
                    if name.kind() == "identifier" {
                        let value = field(parent, "value").map(|v| unwrap_expr(v).kind());
                        let kept = match value {
                            Some(kind) if is_function_kind(kind) => Kept::Function,
                            _ if record => Kept::Record,
                            _ => Kept::Outcome,
                        };
                        return self.follow_names(&[name], kept, depth);
                    }
                    let parts = named(name).into_iter().take(20);
                    let names: Vec<_> = parts
                        .filter_map(|part| match part.kind() {
                            "pair_pattern" => field(part, "value"),
                            "object_assignment_pattern" => field(part, "left"),
                            _ => Some(part),
                        })
                        .collect();
                    return self.follow_names(&names, Kept::Outcome, depth);
                }
                "assignment_expression" if is(parent, "right", node) => {
                    let Some(name) = field(parent, "left").filter(|l| l.kind() == "identifier")
                    else {
                        return no_longer(Fate::Noted);
                    };
                    let kept = if record { Kept::Record } else { Kept::Outcome };
                    let followed = self.follow_names(&[name], kept, depth);
                    let whole = code.parent(parent).map(|p| p.kind());
                    if followed.0 != Fate::Ended || whole == Some("expression_statement") {
                        return followed;
                    }
                    direct = false;
                }
                "return_statement" => {
                    let mut function = parent;
                    while !is_function_kind(function.kind()) {
                        match code.parent(function) {
                            Some(parent) if self.steps.spend(1) => function = parent,
                            _ => return no_longer(Fate::Opens),
                        }
                    }
                    if Some(function) == code.function {
                        return no_longer(code.outcome);
                    }
                    if let Some(name) = field(function, "name") {
                        return self.follow_names(&[name], Kept::Function, depth);
                    }
                    (record, direct) = (false, false);
                    node = function;
                    continue;
                }
                "arguments" | "pair" => direct = false,
                "if_statement" | "expression_statement" | "statement_block" => {
                    return no_longer(Fate::Lost);
                }
                _ => (record, direct) = (false, false),
            }
            node = parent;
        }
        no_longer(Fate::Lost)
    }

    /// What becomes of an outcome that is kept under these names, which are declared or set
    /// together: `const { error, value } = ..`
    fn follow_names(&self, names: &[Node<'a>], kept: Kept, depth: u32) -> Followed {
        let lists = names
            .iter()
            .filter_map(|n| self.code.uses.get(self.text(*n)));
        let mut uses: Vec<Node<'a>> = lists.flatten().copied().collect();
        if !self.steps.spend(uses.len() / 16 + 1) {
            return no_longer(Fate::Opens);
        }
        uses.sort_by_key(Node::start_byte);
        let from = names.first().map_or(0, Node::start_byte);
        let mut worst = Fate::Ended;
        // Where it is no longer in question, and where that is certain.
        let (mut settled, mut certain) = (0..0, 0..0);
        let (mut followed, mut asked) = (false, false);
        for used in uses {
            if !self.steps.spend(1) {
                return no_longer(Fate::Opens);
            }
            let Some(parent) = self.code.parent(used) else {
                continue;
            };
            let at = used.start_byte();
            let is_declared = match parent.kind() {
                "variable_declarator" => field(parent, "name") == Some(used),
                "assignment_expression" => field(parent, "left") == Some(used),
                "pair_pattern" | "array_pattern" | "formal_parameters" => true,
                kind => is_function_kind(kind) && field(parent, "body") != Some(used),
            };
            if is_declared || certain.contains(&at) {
                continue;
            }
            let member = (parent.kind() == "member_expression")
                .then(|| field(parent, "property").map_or("", |p| self.text(p)));
            if let Some(member) = member
                && kept == Kept::Record
                && !matches!(member, "length" | "size")
                && field(parent, "optional_chain").is_none()
            {
                asked = true;
                continue;
            }
            match self.follow(used, kept, depth) {
                (Fate::Opens, _) => return no_longer(Fate::Opens),
                (Fate::Ended, within) => {
                    followed = true;
                    if !within.is_empty() && kept != Kept::Function && at > from {
                        // That an object is there says nothing of what it holds.
                        if kept == Kept::Record || member.is_some() || names.len() > 1 {
                            certain = within.clone();
                        }
                        settled = within;
                    }
                }
                _ if settled.contains(&at) => {}
                (fate, _) => worst = worst.max(fate),
            }
        }
        if asked && !followed {
            worst = worst.max(Fate::Lost);
        }
        no_longer(worst)
    }

    /// `direct`: the condition holds for one outcome only.
    fn follow_branches(&self, statement: Node<'a>, direct: bool, depth: u32) -> Followed {
        let Some(then) = field(statement, "consequence") else {
            return no_longer(Fate::Lost);
        };
        let end = statement.end_byte();
        if self.code.denies(then.start_byte()..end) {
            return no_longer(Fate::Opens);
        }
        let statements = match then.kind() {
            "statement_block" => self.children(then),
            _ => vec![then],
        };
        if self.refuses_within(then, false, DEPTH) {
            let last = statements.iter().rfind(|s| s.kind() != "comment");
            let leaves = last.is_some_and(|s| s.kind() == "return_statement");
            let block = self.code.parent(statement).filter(|_| direct && leaves);
            return (Fate::Ended, end..block.map_or(end, |b| b.end_byte()));
        }
        let other = field(statement, "alternative");
        if other.is_some_and(|other| self.refuses_within(other, false, DEPTH)) {
            return no_longer(Fate::Ended);
        }
        // What is thrown may be caught, and answered there.
        if self.refuses(then) {
            return no_longer(Fate::Lost);
        }
        static LEAVES: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"\breturn\b|\bnext\(").expect("a valid pattern"));
        let text = self.text(then);
        if !self.steps.spend(text.len() / 64 + 1)
            || (LEAVES.is_match(text) && self.code.denies(self.code.rest(end)))
        {
            return no_longer(Fate::Opens);
        }
        // `if (..) ok = true;`
        let mut worst = if other.is_some() {
            Fate::Lost
        } else {
            Fate::Ended
        };
        for statement in statements {
            let set = named(statement)
                .first()
                .copied()
                .filter(|a| a.kind() == "assignment_expression")
                .and_then(|a| field(a, "left"));
            worst = worst.max(match set {
                Some(name) if name.kind() == "identifier" => {
                    self.follow_names(&[name], Kept::Outcome, depth).0
                }
                Some(_) => Fate::Noted,
                None if statement.kind() == "comment" => Fate::Ended,
                None => Fate::Lost,
            });
        }
        no_longer(worst)
    }

    /// Whether `node`, a part of a condition, is to hold for a request to be served, and
    /// whether the other outcome is refused. `None` if the source does not say.
    pub fn wanted(&self, node: Node<'a>) -> Option<(bool, bool)> {
        match self.decision(node, true, DEPTH) {
            Ok(decided) => decided,
            Err(holds) => holds.then_some((true, false)),
        }
    }

    /// The same, but only if the source does say what the outcome is to be.
    pub fn decided(&self, node: Node<'a>) -> Option<(bool, bool)> {
        self.decision(node, true, DEPTH).ok().flatten()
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
                "ternary_expression" if field(parent, "condition") == Some(node) => {
                    let refuses = |side| field(parent, side).is_some_and(|b| self.refuses(b));
                    if refuses("consequence") {
                        return Ok(Some((!holds, true)));
                    } else if refuses("alternative") {
                        return Ok(Some((holds, true)));
                    }
                    break;
                }
                // What a helper returns is decided over where it is called.
                "return_statement" => {}
                "statement_block" if self.code.parent(parent) != self.code.function => break,
                "statement_block" => {}
                kind if is_function_kind(kind) && Some(parent) == self.code.function => {
                    let (wanted, sure) = self.code.decided.ok_or(holds)?;
                    return Ok(Some((wanted == holds, sure)));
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
        self.refuses_within(node, true, DEPTH)
    }

    /// `thrown`: whether throwing an error counts, which may be answered elsewhere.
    fn refuses_within(&self, node: Node<'a>, thrown: bool, depth: u32) -> bool {
        let Some(depth) = depth.checked_sub(1) else {
            return false;
        };
        if !self.steps.spend(1) {
            return false;
        }
        match node.kind() {
            "statement_block" | "else_clause" => {
                let mut statements = self.children(node).into_iter();
                statements.any(|s| self.refuses_within(s, thrown, depth))
            }
            "if_statement" => ["consequence", "alternative"].iter().all(|side| {
                field(node, side).is_some_and(|b| self.refuses_within(b, thrown, depth))
            }),
            "try_statement" => {
                field(node, "body").is_some_and(|b| self.refuses_within(b, thrown, depth))
            }
            "return_statement" | "throw_statement" | "expression_statement" | "call_expression" => {
                let text = self.text(node);
                // What a callback does is not what this statement does.
                let ends = ["=>", "function"].iter().filter_map(|f| text.find(f)).min();
                let text = &text[..ends.unwrap_or(text.len())];
                text.len() <= MAX_STATEMENT
                    && self.steps.spend(text.len() / 64 + 1)
                    && (answers_error(text) || (thrown && throws(text)))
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

fn throws(text: &str) -> bool {
    static THROWN: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\bthrow\b|\breject\(").expect("a valid pattern"));
    THROWN.is_match(text)
}

/// Whether a statement answers with an error, or has Express do so.
fn answers_error(text: &str) -> bool {
    static REFUSAL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)\b(status|sendStatus|writeHead|code)\(\s*[45]\d\d|\bstatusCode\s*=\s*[45]\d\d|\bnext\(\s*[^\s)]",
        )
        .expect("a valid pattern")
    });
    REFUSAL.is_match(text)
}
