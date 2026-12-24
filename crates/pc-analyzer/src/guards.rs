//! What hangs on a condition: whether it is to hold for a request to be served, and whether
//! one who sends something else is told so plainly.

use crate::examples::Reader;
use crate::interp::{field, is_function_kind, named, unwrap_expr};
use crate::routes::Span;
use regex::Regex;
use std::cell::Cell;
use std::collections::HashMap;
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
    pub too_large: bool,
    /// What the outcome of the whole function is to be where it is called, and whether the
    /// other is refused, if it is seen.
    decided: Option<(bool, bool)>,
}

impl<'a> Code<'a> {
    pub fn called(decided: Option<(bool, bool)>) -> Self {
        Self {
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
        nodes
    }

    pub fn parent(&self, node: Node<'a>) -> Option<Node<'a>> {
        let known = self.parents.get(&node.id()).copied();
        known.or_else(|| if self.too_large { node.parent() } else { None })
    }
}

/// Whether a 401 or a 403 is answered in `text`, or something is refused in words like it.
pub(crate) fn denies(text: &str) -> bool {
    static DENIAL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)\b40[13]\b|unauthori[sz]ed|unauthenticated|forbidden|\bden(?:y|ied)|redirect\([^)\n]{0,80}\b(?:log|sign)-?in\b",
        )
        .expect("a valid pattern")
    });
    // "Invalid token", INVALID_TOKEN, invalidToken, "Wrong user name or password".
    static WRONG: LazyLock<Regex> = LazyLock::new(|| {
        let wrong = "(?:invalid|wrong|bad|missing|incorrect|expired)";
        let secret = "(?:token|secret|password|credential|signature|otp)";
        // A country's code and a sort key are not secrets, so these stand right after it.
        let short = r"(?:api[ _-]?key|key|pin|code)s?(?-i:[^a-z]|$)";
        Regex::new(&format!(
            r"(?i){wrong}(?:(?:[ _-]+\w+){{0,3}}[ _-]*{secret}|[ _-]*{short})|{secret}s?[ _-]*(?:(?:is|are|was|has|not)[ _-]+)?(?:{wrong}|valid\b)"
        ))
        .expect("a valid pattern")
    });
    DENIAL.is_match(text) || WRONG.is_match(text)
}

/// Where values are told though the endpoint is closed to some: the condition, the answer to
/// everything else, and what is declared for the two.
#[derive(Clone, Default)]
pub(crate) struct Place<'a> {
    pub spans: Vec<Span>,
    /// Names declared in the function that stand for the values.
    pub names: Vec<&'a str>,
}

impl Place<'_> {
    pub fn holds(&self, (file, from, to): Span) -> bool {
        let mut spans = self.spans.iter();
        spans.any(|(f, start, end)| *f == file && *start <= from && to <= *end)
    }
}

impl<'a> Reader<'_, 'a> {
    /// `nodes`, with the declarations that the names in `list` lead to.
    pub fn place(&self, nodes: &[Node<'a>], list: Node<'a>) -> Place<'a> {
        let span = |n: &Node<'a>| (self.file, n.start_byte(), n.end_byte());
        let mut place = Place {
            spans: nodes.iter().map(span).collect(),
            names: Vec::new(),
        };
        let mut todo = vec![list];
        while let Some(node) = todo.pop() {
            let name = self.text(node);
            if !matches!(node.kind(), "identifier" | "shorthand_property_identifier") {
                todo.extend(self.children(node));
            } else if let Some(value) = self.locals.get(name)
                && !place.names.contains(&name)
            {
                place.names.push(name);
                place
                    .spans
                    .extend(self.code.parent(*value).as_ref().map(span));
                todo.push(*value);
            }
        }
        place
    }

    /// The place of `input !== 'a'` or `!list.includes(input)`, given as `node`, if whatever
    /// does not pass it is refused plainly in the same statement.
    pub fn refusal(&self, node: Node<'a>, list: Node<'a>) -> Option<Place<'a>> {
        let operator = field(node, "operator").map_or("", |op| op.kind());
        // Whether what is looked at holds for all that is not listed.
        let mut refused = operator.starts_with('!');
        let mut at = node;
        while self.steps.spend(1) {
            let parent = self.code.parent(at)?;
            match parent.kind() {
                "parenthesized_expression" => {}
                "unary_expression" if self.text(parent).starts_with('!') => refused = !refused,
                "binary_expression"
                    if refused && field(parent, "operator").is_some_and(|op| op.kind() == "||") => {
                }
                "if_statement" if refused && field(parent, "condition") == Some(at) => {
                    return Some(self.place(&[node, self.plain_answer(parent)?], list));
                }
                _ => return None,
            }
            at = parent;
        }
        None
    }

    /// The place of a validator's `call`, if its failure is refused plainly: in an `if` around
    /// it, or in the statement after the one that keeps the outcome, where nothing can have
    /// noted it before.
    pub fn outcome(&self, call: Node<'a>, schema: Node<'a>) -> Option<Place<'a>> {
        self.asked(call, schema, |kept, member| match member {
            "" => vec![
                format!("!{kept}.success"),
                format!("{kept}.error"),
                format!("!{kept}.isEmpty()"),
            ],
            "error" => vec![kept.to_owned()],
            "success" => vec![format!("!{kept}")],
            _ => Vec::new(),
        })
    }

    /// The place of `u.id === id` in `users.find((u) => u.id === id)`, if one that is not
    /// there is refused plainly, or the record is the answer.
    pub fn record(&self, node: Node<'a>) -> Option<Place<'a>> {
        let mut callback = node;
        while !is_function_kind(callback.kind()) {
            let around = self.code.parent(callback).filter(|_| self.steps.spend(1))?;
            callback = match around.kind() {
                "parenthesized_expression" | "return_statement" | "statement_block" => around,
                // What else is asked of the record is refused in the same way.
                "binary_expression"
                    if field(around, "operator").is_some_and(|op| op.kind() == "&&") =>
                {
                    around
                }
                kind if is_function_kind(kind) => around,
                _ => return None,
            };
        }
        let call = self.code.parent(self.code.parent(callback)?)?;
        let callee = field(call, "function")?;
        if self.text(field(callee, "property")?) != "find" {
            return None;
        }
        let list = field(callee, "object")?;
        let there = |kept: &str, member: &str| match member {
            "" => vec![format!("!{kept}")],
            _ => Vec::new(),
        };
        self.asked(call, list, there).or_else(|| {
            let answer = self.code.parent(self.code.parent(self.whole(call))?)?;
            let method = field(field(answer, "function")?, "property")?;
            let ends = self.code.parent(answer)?.kind();
            (matches!(self.text(method), "json" | "jsonp" | "send")
                && matches!(
                    ends,
                    "expression_statement" | "return_statement" | "arrow_function"
                ))
            .then(|| self.place(&[call], list))
        })
    }

    /// `await (x)` around `x`.
    fn whole(&self, node: Node<'a>) -> Node<'a> {
        let mut node = node;
        while let Some(parent) = self.code.parent(node)
            && matches!(
                parent.kind(),
                "parenthesized_expression" | "await_expression"
            )
            && self.steps.spend(1)
            && self.code.parent(parent).map(|p| p.kind()) != Some("if_statement")
        {
            node = parent;
        }
        node
    }

    /// The place of `call` where its outcome is asked for at once and refused plainly.
    /// `failed` gives the conditions that say so of a name, or of a member kept under a name.
    fn asked(
        &self,
        call: Node<'a>,
        list: Node<'a>,
        failed: impl Fn(&str, &str) -> Vec<String>,
    ) -> Option<Place<'a>> {
        let whole = self.whole(call);
        let reads = |statement: Node<'a>, conditions: Vec<String>| {
            let condition = self.text(unwrap_expr(field(statement, "condition")?));
            conditions.iter().any(|c| c == condition).then_some(())
        };
        let parent = self.code.parent(whole)?;
        if parent.kind() != "variable_declarator" {
            // `if (!schema.safeParse(req.body).success) return ..`
            let mut at = parent;
            while at.kind() != "if_statement" {
                let is_part = matches!(
                    at.kind(),
                    "member_expression"
                        | "call_expression"
                        | "unary_expression"
                        | "parenthesized_expression"
                );
                at = (self.code.parent(at)).filter(|_| is_part && self.steps.spend(1))?;
            }
            reads(at, failed(self.text(whole), ""))?;
            return Some(self.place(&[whole, self.plain_answer(at)?], list));
        }
        let name = field(parent, "name")?;
        let conditions = match name.kind() {
            "identifier" => failed(self.text(name), ""),
            "object_pattern" => self
                .children(name)
                .into_iter()
                .flat_map(|part| {
                    let key = field(part, "key").unwrap_or(part);
                    let kept = field(part, "value").unwrap_or(part);
                    failed(self.text(kept), self.text(key))
                })
                .collect(),
            _ => return None,
        };
        let declaration = self.code.parent(parent)?;
        if named(declaration).len() != 1 {
            return None;
        }
        let statements = self.children(self.code.parent(declaration)?);
        let mut after = statements.into_iter().skip_while(|s| *s != declaration);
        let next = after.nth(1).filter(|s| s.kind() == "if_statement")?;
        reads(next, conditions)?;
        Some(self.place(&[declaration, self.plain_answer(next)?], list))
    }

    /// What an `if` does, if that is no more than to answer 400, 404 or 422 and to leave.
    fn plain_answer(&self, statement: Node<'a>) -> Option<Node<'a>> {
        let then = field(statement, "consequence")?;
        let statements = match then.kind() {
            "statement_block" => self.children(then),
            _ => vec![then],
        };
        let (last, before) = statements.split_last()?;
        let answers = |statement: &Node<'a>| {
            let made = named(*statement).first().map(|e| unwrap_expr(*e));
            made.is_some_and(|e| {
                matches!(e.kind(), "call_expression" | "assignment_expression")
                    && statuses(before_callbacks(self.text(e))).next().is_some()
            })
        };
        let text = self.text(then);
        (last.kind() == "return_statement"
            && before.iter().all(|s| s.kind() == "expression_statement")
            && text.len() <= MAX_STATEMENT
            && self.steps.spend(text.len() / 64 + 1)
            && statements.iter().any(answers)
            && statuses(text).all(|status| matches!(status, "400" | "404" | "422"))
            && !text.contains("next(")
            && !denies(text))
        .then_some(then)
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
            "return_statement" | "throw_statement" | "expression_statement" | "call_expression" => {
                let text = before_callbacks(self.text(node));
                text.len() <= MAX_STATEMENT
                    && self.steps.spend(text.len() / 64 + 1)
                    && (answers_error(text) || throws(text))
            }
            _ => false,
        }
    }

    /// The values that a `switch` has a case for, without those it refuses.
    pub fn accepted_cases(&self, statement: Node<'a>) -> Vec<Node<'a>> {
        let cases = field(statement, "body").map(|body| self.children(body));
        let mut accepted = Vec::new();
        // Each with its own statements, or those it falls through to.
        let mut refused = false;
        for case in cases.unwrap_or_default().into_iter().rev() {
            let value = field(case, "value");
            let mut own = self.children(case);
            own.retain(|s| Some(*s) != value);
            if !own.is_empty() {
                refused = own.iter().any(|s| self.refuses(*s));
            }
            accepted.extend(value.filter(|_| !refused));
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

/// What a callback does is not what the statement does that hands it over.
fn before_callbacks(text: &str) -> &str {
    let ends = ["=>", "function"].iter().filter_map(|f| text.find(f)).min();
    &text[..ends.unwrap_or(text.len())]
}

/// The statuses that are set, as they are written.
fn statuses(text: &str) -> impl Iterator<Item = &str> {
    static STATUS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"\b(?:status|sendStatus|writeHead|code)\(\s*([^),]*)|\bstatusCode\s*=\s*([^;,\n]*)",
        )
        .expect("a valid pattern")
    });
    let found = STATUS.captures_iter(text);
    found.filter_map(|c| Some(c.get(1).or_else(|| c.get(2))?.as_str().trim()))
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
