//! All the code that runs for one endpoint, looked at once more when its inputs are known:
//! whether it is closed to some, and which texts stand where in it.

use crate::guards::{Place, Steps, denies};
use crate::interp::{Func, Interp, Item, Object, Value, field, unwrap_expr};
use crate::routes::Span;
use regex::{Regex, RegexBuilder};
use std::collections::HashSet;
use tree_sitter::Node;

/// Work for one endpoint. One that takes more is taken for closed.
const STEPS: usize = 50_000;
/// Links of `a.b.c`, and values within values.
const DEPTH: usize = 16;
/// Shorter texts are not taken for a part of another.
const MIN_PART: usize = 3;

/// Something to read. With `at`, a name stands there for it.
struct Code<'a> {
    file: usize,
    scope: usize,
    this: Option<usize>,
    node: Node<'a>,
    at: Option<Span>,
}

enum Text {
    Literal(String),
    Key(String),
    Pattern(String, Option<Regex>),
}

pub(crate) struct Chain<'i, 'a> {
    interp: &'i Interp<'a>,
    steps: Steps,
    /// Whether 401 or 403 is answered anywhere, or something was not read.
    pub closed: bool,
    texts: Vec<(Text, Span)>,
    names: Vec<(&'a str, Span)>,
    seen: HashSet<(usize, Option<Span>)>,
    todo: Vec<Code<'a>>,
}

impl<'i, 'a> Chain<'i, 'a> {
    /// Reads the middlewares and the handler, as registered and as functions, and every
    /// function of the project that they name. `left` is what may still be spent.
    pub fn read(interp: &'i Interp<'a>, items: &[&Item<'a>], left: usize) -> Self {
        let mut chain = Self {
            interp,
            steps: Steps::new(STEPS.min(left)),
            closed: false,
            texts: Vec::new(),
            names: Vec::new(),
            seen: HashSet::new(),
            todo: Vec::new(),
        };
        for item in items {
            chain.closed |= interp.is_unread(item);
            if let Some((file, node, scope)) = item.source {
                chain.todo.push(Code {
                    file,
                    scope,
                    this: None,
                    node,
                    at: None,
                });
            }
            item.funcs().iter().for_each(|f| chain.later(f));
        }
        while let Some(code) = chain.todo.pop() {
            chain.walk(&code);
        }
        chain
    }

    pub fn spent(&self, left: usize) -> usize {
        STEPS.min(left) - self.steps.left()
    }

    /// Whether `value` is spoken of outside the place that tells it.
    pub fn mentions(&self, value: &str, place: &Place<'a>) -> bool {
        let value = value.to_lowercase();
        self.steps.left() == 0
            || (self.names.iter()).any(|(name, at)| place.names.contains(name) && !place.holds(*at))
            || (self.texts.iter()).any(|(text, at)| text.speaks_of(&value) && !place.holds(*at))
    }

    fn later(&mut self, func: &Func<'a>) {
        self.todo.push(Code {
            file: func.file,
            scope: func.scope,
            this: func.this,
            node: func.node,
            at: None,
        });
    }

    fn text(&self, file: usize, node: Node<'_>) -> &'a str {
        let files: &'a [pc_js::SourceFile] = self.interp.files;
        files[file]
            .source
            .get(node.byte_range())
            .unwrap_or_default()
    }

    fn walk(&mut self, code: &Code<'a>) {
        if self.seen.contains(&(code.node.id(), code.at)) {
            return;
        }
        let text = self.text(code.file, code.node);
        self.closed |= !self.steps.spend(text.len() / 256 + 1) || denies(text);
        let mut stack = vec![code.node];
        while let Some(node) = stack.pop() {
            if !self.steps.spend(1) {
                self.closed = true;
                return;
            }
            if !self.seen.insert((node.id(), code.at)) {
                continue;
            }
            let own = (code.file, node.start_byte(), node.end_byte());
            let at = code.at.unwrap_or(own);
            let text = || self.text(code.file, node);
            match node.kind() {
                "comment" => continue,
                "string" | "template_string" => {
                    let text = text().trim_matches(['"', '\'', '`']).to_lowercase();
                    self.texts.push((Text::Literal(text), at));
                }
                "number" => {
                    let text = text().replace('_', "");
                    self.texts.push((Text::Literal(text), at));
                }
                "regex" => {
                    let pattern = field(node, "pattern").map_or("", |p| self.text(code.file, p));
                    self.steps.spend(100);
                    let limited = RegexBuilder::new(pattern)
                        .case_insensitive(true)
                        .size_limit(1 << 18)
                        .build();
                    let text = Text::Pattern(pattern.to_lowercase(), limited.ok());
                    self.texts.push((text, at));
                    continue;
                }
                "pair" | "method_definition" => {
                    let key = field(node, "key").or_else(|| field(node, "name"));
                    if let Some(key) = key.filter(|k| k.kind() == "property_identifier") {
                        let key = self.text(code.file, key).to_lowercase();
                        self.texts.push((Text::Key(key), at));
                    }
                }
                kind @ ("identifier" | "shorthand_property_identifier") => {
                    let name = text();
                    if kind != "identifier" {
                        self.texts.push((Text::Key(name.to_lowercase()), at));
                    }
                    if code.at.is_none() {
                        self.names.push((name, at));
                    }
                    let value = self.interp.lookup(code.scope, name);
                    self.value(&value, at, DEPTH);
                }
                "member_expression" => {
                    let value = self.member(code, node);
                    if self.value(&value, at, DEPTH) {
                        continue;
                    }
                }
                _ => {}
            }
            stack.extend(node.named_children(&mut node.walk()));
        }
    }

    /// What `a.b.c` or `this.b` stands for.
    fn member(&self, code: &Code<'a>, node: Node<'a>) -> Value<'a> {
        let mut node = node;
        let mut names = Vec::new();
        while node.kind() == "member_expression" && names.len() < DEPTH {
            let (Some(object), Some(property)) = (field(node, "object"), field(node, "property"))
            else {
                return Value::Unknown;
            };
            names.push(self.text(code.file, property));
            node = unwrap_expr(object);
        }
        let base = match (node.kind(), code.this) {
            ("identifier", _) => self.interp.lookup(code.scope, self.text(code.file, node)),
            ("this", Some(this)) => Value::Obj(this),
            _ => return Value::Unknown,
        };
        names.iter().rev().fold(base, |value, name| match value {
            Value::Obj(id) => match &self.interp.objects[id] {
                Object::Plain(map) => map.get(name).cloned().unwrap_or(Value::Unknown),
                _ => Value::Unknown,
            },
            _ => Value::Unknown,
        })
    }

    /// Notes the texts that a name stands for at `at`, or the code it names. False if it is
    /// not known what that is.
    fn value(&mut self, value: &Value<'a>, at: Span, depth: usize) -> bool {
        let Some(depth) = depth.checked_sub(1).filter(|_| self.steps.spend(1)) else {
            return true;
        };
        match value {
            Value::Str(text) => self.texts.push((Text::Literal(text.to_lowercase()), at)),
            Value::Num(text) => self.texts.push((Text::Literal(text.replace('_', "")), at)),
            Value::Array(list) => {
                // The fields of records are asked for one by one.
                let items = list.items.iter().map(|item| &item.value);
                for value in items.filter(|v| !matches!(v, Value::Obj(_))) {
                    self.value(value, at, depth);
                }
            }
            Value::Obj(id) => {
                let interp = self.interp;
                let Object::Plain(map) = &interp.objects[*id] else {
                    return false;
                };
                for (key, value) in map {
                    self.texts.push((Text::Key(key.to_lowercase()), at));
                    if !matches!(value, Value::Func(_) | Value::Class(_) | Value::Wrapped(_)) {
                        self.value(value, at, depth);
                    }
                }
            }
            Value::Source(file, node, scope, funcs) => {
                self.todo.push(Code {
                    file: *file,
                    scope: *scope,
                    this: None,
                    node: *node,
                    at: Some(at),
                });
                funcs.iter().for_each(|f| self.later(f));
            }
            Value::Func(func) | Value::Class(func) => self.later(func),
            Value::Wrapped(funcs) => funcs.iter().for_each(|f| self.later(f)),
            Value::Unknown | Value::Package(_) => return false,
        }
        true
    }
}

impl Text {
    /// Whether it is `value`, a part of it (`startsWith('adm')`), or holds it as a word.
    fn speaks_of(&self, value: &str) -> bool {
        match self {
            Self::Key(key) => key == value,
            Self::Pattern(pattern, regex) => {
                pattern.contains(value) || regex.as_ref().is_some_and(|r| r.is_match(value))
            }
            Self::Literal(text) => {
                let is_part = text.len() >= MIN_PART && value.contains(&**text);
                let is_edge = |c: Option<char>| !c.is_some_and(char::is_alphanumeric);
                let mut found = text.match_indices(value);
                let words = !text.contains(char::is_whitespace);
                text == value.trim_start_matches('-')
                    || is_part
                    || (words
                        && found.any(|(from, _)| {
                            is_edge(text[..from].chars().next_back())
                                && is_edge(text[from + value.len()..].chars().next())
                        }))
            }
        }
    }
}
