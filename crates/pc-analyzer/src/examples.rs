//! Values the source says an input takes, for forming an ordinary request: from comparisons,
//! lists, validators and the data an id is looked up in. Never a secret.

use crate::chain::Chain;
use crate::guards::{Code, Place, Steps};
use crate::interp::{
    Interp, Item, MAX_NAME, Object, Value, field, is_function_kind, named, unwrap_expr,
};
use crate::secrets::is_secret_name;
use pc_core::ParamLocation;
use regex_syntax::hir::{Class, Hir, HirKind};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use tree_sitter::Node;

/// Kept for one input.
const MAX_EXAMPLES: usize = 5;
const MAX_LENGTH: usize = 64;
/// Read from one list, and collected for one endpoint.
const MAX_LISTED: usize = 20;
const MAX_COLLECTED: usize = 500;
const DEPTH: u32 = 16;
/// Work for the examples of one endpoint, and for those of all together.
const STEPS: usize = 50_000;
pub(crate) const ALL_STEPS: usize = 10_000_000;

/// Values that only show of what kind an input is.
const SHAPES: [&str; 6] = [
    "user@example.com",
    "https://example.com/",
    "3f2504e0-4f89-41d3-9a0c-0305e82c3301",
    "true",
    "2024-01-01",
    "2024-01-01T00:00:00Z",
];

/// How sure it is that a value is accepted. The surest come first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Rank {
    /// The id of a record that the endpoint looks up.
    Stored,
    /// Anything else is refused, or a validator lists it.
    Listed,
    /// It is made from a pattern that a validator asks for.
    Matched,
    /// The code has a case for it.
    Compared,
    /// What the code uses when nothing is sent.
    Default,
    /// Only the kind of value is known.
    Kind,
}

/// Whether a value may be told of an endpoint that is closed to some.
#[derive(Clone)]
pub(crate) enum Basis<'a> {
    /// It says only of what kind the input is.
    Free,
    /// Something hangs on it, which may be what opens a closed door.
    Condition,
    /// Everything else is refused plainly there, so it may be told unless the code speaks of
    /// it anywhere else.
    Allowed(Rc<Place<'a>>),
}

impl<'a> Basis<'a> {
    pub fn of(place: Option<Place<'a>>) -> Self {
        place.map_or(Self::Condition, |place| Self::Allowed(Rc::new(place)))
    }

    /// That of a value which a validator names: `written` is where that stands, `refused`
    /// where its failure is refused plainly.
    pub fn validated(rank: Rank, text: &str, written: &Self, refused: &Self) -> Self {
        match rank {
            Rank::Kind if text == "1" || SHAPES.contains(&text) => Self::Free,
            Rank::Default => written.clone(),
            Rank::Matched => Self::Condition,
            _ => refused.clone(),
        }
    }
}

struct Found<'a> {
    location: ParamLocation,
    name: String,
    rank: Rank,
    text: String,
    basis: Basis<'a>,
}

/// What was found for the inputs of one endpoint.
pub(crate) struct Examples<'a> {
    found: Vec<Found<'a>>,
    /// Whether the endpoint is closed to some: a function of it answers 401 or 403, or was
    /// not read.
    pub closed: bool,
    /// For each time that the outcome of all validators is asked for, where failure is
    /// refused plainly, if it is.
    pub asked: Vec<Option<Place<'a>>>,
    /// Inputs that go by the name of a secret somewhere.
    hidden: HashSet<(ParamLocation, String)>,
    pub steps: Steps,
}

impl<'a> Examples<'a> {
    /// `left` is what all endpoints together may still spend.
    pub fn new(left: usize) -> Self {
        Self {
            found: Vec::new(),
            closed: false,
            asked: Vec::new(),
            hidden: HashSet::new(),
            steps: Steps::new(STEPS.min(left)),
        }
    }

    pub fn add(
        &mut self,
        (location, name): (ParamLocation, &str),
        rank: Rank,
        text: String,
        basis: Basis<'a>,
    ) {
        if self.found.len() < MAX_COLLECTED
            && !matches!(location, ParamLocation::Cookie | ParamLocation::File)
            && !(location == ParamLocation::Header && is_set_by_the_sender(name))
            && !is_secret_name(name)
            && is_plain(&text)
            // A key may be made like an id.
            && (!is_uuid(&text) || matches!(rank, Rank::Stored | Rank::Kind))
        {
            self.found.push(Found {
                location,
                name: name.to_owned(),
                rank,
                text,
                basis,
            });
        }
    }

    /// To be called when all functions of the endpoint were read: if it is closed to some,
    /// keeps only what may be told of it. Returns the work done, at most `left`.
    pub fn settle(&mut self, interp: &Interp<'a>, items: &[&Item<'a>], left: usize) -> usize {
        let is_free = |found: &Found<'_>| matches!(found.basis, Basis::Free);
        if self.found.iter().all(is_free) {
            return 0;
        }
        let chain = Chain::read(interp, items, left);
        if self.closed || chain.closed {
            self.found.retain(|found| match &found.basis {
                Basis::Free => true,
                Basis::Condition => false,
                Basis::Allowed(place) => !chain.mentions(&found.text, place),
            });
        }
        chain.spent(left)
    }

    /// Nothing is told of an input that the code keeps under the name `kept_as`, if that is
    /// the name of a secret.
    pub fn is_kept_as(&mut self, location: ParamLocation, name: &str, kept_as: &str) {
        if !name.is_empty() && is_secret_name(kept_as) {
            self.hidden.insert((location, name.to_owned()));
        }
    }

    pub fn is_empty(&self) -> bool {
        self.found.is_empty() || self.steps.left() == 0
    }

    /// The best values for one input, none of them among `secrets`.
    pub fn best(
        &self,
        location: ParamLocation,
        name: &str,
        secrets: &HashSet<String>,
    ) -> Vec<String> {
        let same = |n: &str| match location {
            ParamLocation::Header => n.eq_ignore_ascii_case(name),
            _ => n == name,
        };
        if self.is_empty() || self.hidden.iter().any(|(l, n)| *l == location && same(n)) {
            return Vec::new();
        }
        let of_input = |f: &&Found<'_>| {
            f.location == location
                && same(&f.name)
                && (f.rank == Rank::Kind || !secrets.contains(&f.text))
        };
        let mut found: Vec<_> = self.found.iter().filter(of_input).collect();
        // Stable, so equally sure ones stay as the source has them.
        found.sort_by_key(|f| f.rank);
        let mut out: Vec<String> = Vec::new();
        for Found { text, .. } in found {
            if out.len() < MAX_EXAMPLES && !out.contains(text) {
                out.push(text.clone());
            }
        }
        out
    }
}

/// Headers that follow from how a request is sent.
fn is_set_by_the_sender(header: &str) -> bool {
    let header = header.to_ascii_lowercase();
    header.starts_with("content-")
        || matches!(
            header.as_str(),
            "host" | "connection" | "transfer-encoding" | "upgrade"
        )
}

/// `id`, `userId`, `order_ids`: what records are told apart by.
pub(crate) fn is_id(name: &str) -> bool {
    let name = name.strip_suffix('s').unwrap_or(name);
    let lower = name.to_ascii_lowercase();
    matches!(lower.as_str(), "id" | "_id" | "uuid" | "guid")
        || name.ends_with("Id")
        || name.ends_with("ID")
        || lower.ends_with("_id")
        || lower.ends_with("-id")
        || lower.ends_with("uuid")
}

fn is_uuid(text: &str) -> bool {
    text.len() == 36 && text.bytes().filter(|b| *b == b'-').count() == 4
}

/// Short, printable, without markup, and not made like a key or a password.
pub(crate) fn is_plain(text: &str) -> bool {
    let has = |test: fn(&char) -> bool| text.chars().any(|c| test(&c));
    let known = [
        "eyJ", "sk_", "sk-", "pk_", "rk_", "ghp_", "gho_", "xox", "AKIA", "AIza", "$2",
    ];
    let word = !has(|c| c.is_whitespace() || matches!(c, '/' | '.' | '@' | ':'));
    let mixed = has(char::is_ascii_digit)
        && has(char::is_ascii_alphabetic)
        && (text.len() >= 20
            || (text.len() >= 10
                && has(char::is_ascii_lowercase)
                && has(char::is_ascii_uppercase)));
    !text.trim().is_empty()
        && text.len() <= MAX_LENGTH
        && !has(|c| c.is_control() || matches!(c, '<' | '>' | '"' | '\'' | '`' | '\\'))
        && !matches!(text, "undefined" | "null" | "NaN")
        && !known.iter().any(|k| text.starts_with(k))
        && (is_uuid(text) || !(word && mixed))
}

/// Reads values out of expressions, seen from one place in the source.
#[derive(Clone, Copy)]
pub(crate) struct Reader<'i, 'a> {
    pub interp: &'i Interp<'a>,
    pub file: usize,
    pub scope: usize,
    /// What the names declared in the function stand for.
    pub locals: &'i HashMap<&'a str, Node<'a>>,
    pub code: &'i Code<'a>,
    pub steps: &'i Steps,
}

impl<'a> Reader<'_, 'a> {
    pub fn text(&self, node: Node<'_>) -> &'a str {
        let files: &'a [pc_js::SourceFile] = self.interp.files;
        files[self.file]
            .source
            .get(node.byte_range())
            .unwrap_or_default()
    }

    /// A literal, as a request would carry it.
    fn literal(&self, node: Node<'a>) -> Option<String> {
        match node.kind() {
            "string" | "template_string" => {
                let text = pc_js::string_value(&self.interp.files[self.file], node)?;
                // Escapes are not decoded: such a value is left out.
                (!text.contains('\\')).then_some(text)
            }
            "number" => number(self.text(node)),
            "true" | "false" => Some(self.text(node).to_owned()),
            "unary_expression" if self.text(node).starts_with('-') => {
                let inner = field(node, "argument")?;
                (inner.kind() == "number")
                    .then(|| number(self.text(inner)).map(|n| format!("-{n}")))?
            }
            _ => None,
        }
    }

    /// The value of a name or member, where the interpreter knows it.
    fn value(&self, node: Node<'a>) -> Value<'a> {
        let mut node = unwrap_expr(node);
        let mut members = Vec::new();
        while node.kind() == "member_expression" && members.len() < DEPTH as usize {
            let (Some(object), Some(property)) = (field(node, "object"), field(node, "property"))
            else {
                return Value::Unknown;
            };
            members.push(self.text(property));
            node = unwrap_expr(object);
        }
        if node.kind() != "identifier" {
            return Value::Unknown;
        }
        let base = self.interp.lookup(self.scope, self.text(node));
        members.iter().rev().fold(base, |value, name| {
            self.property(&value, name).unwrap_or(Value::Unknown)
        })
    }

    fn property(&self, value: &Value<'a>, name: &str) -> Option<Value<'a>> {
        match value {
            Value::Obj(id) => match &self.interp.objects[*id] {
                Object::Plain(map) => map.get(name).cloned(),
                _ => None,
            },
            _ => None,
        }
    }

    /// What a name declared in the function stands for.
    fn local(&self, node: Node<'a>) -> Node<'a> {
        let node = unwrap_expr(node);
        match node.kind() {
            "identifier" => self.locals.get(self.text(node)).copied().unwrap_or(node),
            _ => node,
        }
    }

    /// What an expression stands for, through every name it goes by in the function. `None`
    /// if one of them is the name of a secret: `=== ADMIN_TOKEN`.
    fn followed(&self, node: Node<'a>) -> Option<Node<'a>> {
        let mut node = unwrap_expr(node);
        for _ in 0..DEPTH {
            if !matches!(node.kind(), "identifier" | "member_expression") {
                return Some(node);
            }
            if !self.steps.spend(1) || is_secret_name(self.text(node)) {
                return None;
            }
            let next = unwrap_expr(self.local(node));
            if next == node {
                return Some(node);
            }
            node = next;
        }
        None
    }

    /// The constants an expression holds: one, or those of a list, a set or a map's keys.
    pub fn constants(&self, node: Node<'a>) -> Vec<String> {
        self.constants_within(node, DEPTH)
    }

    fn constants_within(&self, node: Node<'a>, depth: u32) -> Vec<String> {
        let Some(depth) = depth.checked_sub(1).filter(|_| self.steps.spend(1)) else {
            return Vec::new();
        };
        let Some(node) = self.followed(node) else {
            return Vec::new();
        };
        if let Some(text) = self.literal(node) {
            return vec![text];
        }
        let first = || {
            let args = field(node, "arguments").map(|a| self.children(a));
            args.unwrap_or_default().first().copied()
        };
        match node.kind() {
            "array" => self
                .children(node)
                .into_iter()
                .take(MAX_LISTED)
                .flat_map(|item| self.constants_within(item, depth))
                .take(MAX_LISTED)
                .collect(),
            "object" => self
                .children(node)
                .into_iter()
                .filter_map(|pair| field(pair, "key"))
                .take(MAX_LISTED)
                .map(|key| self.text(key).trim_matches(['"', '\'']).to_owned())
                .collect(),
            "new_expression" => {
                let made = field(node, "constructor").map_or("", |c| self.text(c));
                match (made, first()) {
                    ("Set", Some(list)) => self.constants_within(list, depth),
                    ("Map", Some(list)) => {
                        let Some(list) = self.followed(list) else {
                            return Vec::new();
                        };
                        let pairs = self.children(list).into_iter().take(MAX_LISTED);
                        let keys = pairs.filter_map(|p| self.children(p).first().copied());
                        keys.flat_map(|key| self.constants_within(key, depth))
                            .take(MAX_LISTED)
                            .collect()
                    }
                    _ => Vec::new(),
                }
            }
            "call_expression" => match (field(node, "function"), first()) {
                (Some(callee), Some(of)) => match self.text(callee) {
                    "Object.keys" | "Object.freeze" => self.constants_within(of, depth),
                    "Object.values" => self.object_values(of),
                    _ => Vec::new(),
                },
                _ => Vec::new(),
            },
            _ => self.listed(&self.value(node)),
        }
    }

    /// The keys of a table that values are looked up in.
    pub fn keys(&self, table: Node<'a>) -> Vec<String> {
        let Some(table) = self.followed(table) else {
            return Vec::new();
        };
        let known = table.kind() == "object" || matches!(self.value(table), Value::Obj(_));
        if known {
            self.constants(table)
        } else {
            Vec::new()
        }
    }

    fn listed(&self, value: &Value<'a>) -> Vec<String> {
        match value {
            Value::Str(text) => vec![text.to_string()],
            Value::Num(text) => number(text).into_iter().collect(),
            Value::Array(list) => list
                .items
                .iter()
                .take(MAX_LISTED)
                .filter_map(|item| match &item.value {
                    // The key of a map's entry.
                    Value::Array(pair) => self.single(&pair.items.first()?.value),
                    value => self.single(value),
                })
                .collect(),
            Value::Obj(id) => match &self.interp.objects[*id] {
                Object::Plain(map) => map
                    .keys()
                    .take(MAX_LISTED)
                    .map(|k| (*k).to_owned())
                    .collect(),
                _ => Vec::new(),
            },
            _ => Vec::new(),
        }
    }

    fn single(&self, value: &Value<'a>) -> Option<String> {
        match value {
            Value::Str(text) => Some(text.to_string()),
            Value::Num(text) => number(text),
            _ => None,
        }
    }

    fn object_values(&self, node: Node<'a>) -> Vec<String> {
        let Some(node) = self.followed(node) else {
            return Vec::new();
        };
        if node.kind() == "object" {
            let pairs = self.children(node).into_iter();
            let values = pairs.filter_map(|p| field(p, "value"));
            return values
                .take(MAX_LISTED)
                .filter_map(|v| self.literal(v))
                .collect();
        }
        match self.value(node) {
            Value::Obj(id) => match &self.interp.objects[id] {
                Object::Plain(map) => map
                    .values()
                    .take(MAX_LISTED)
                    .filter_map(|v| self.single(v))
                    .collect(),
                _ => Vec::new(),
            },
            _ => Vec::new(),
        }
    }

    /// The ids in `users.find((u) => u.id === ..)`: `member` is `u.id`.
    pub fn looked_up(&self, member: Node<'a>) -> (Rank, Vec<String>) {
        let member = unwrap_expr(member);
        let property = field(member, "property").unwrap_or(member);
        let rank = match is_id(self.text(property)) {
            true => Rank::Stored,
            false => Rank::Listed,
        };
        (rank, self.of_records(member))
    }

    fn of_records(&self, member: Node<'a>) -> Vec<String> {
        let member = unwrap_expr(member);
        let (record, property) = match member.kind() {
            "member_expression" => match (field(member, "object"), field(member, "property")) {
                (Some(o), Some(p)) if o.kind() == "identifier" => (Some(self.text(o)), p),
                _ => return Vec::new(),
            },
            // `({ id }) => id === ..`
            "identifier" => (None, member),
            _ => return Vec::new(),
        };
        let property = self.text(property);
        if is_secret_name(property) {
            return Vec::new();
        }
        let mut node = member;
        while let Some(parent) = self.code.parent(node).filter(|_| self.steps.spend(1)) {
            node = parent;
            if !is_function_kind(node.kind()) {
                continue;
            }
            let Some(first) = crate::interp::param_patterns(node).first().copied() else {
                continue;
            };
            let binds = match record {
                Some(record) => self.text(first) == record,
                None => {
                    first.kind() == "object_pattern"
                        && named(first).iter().any(|p| self.text(*p) == property)
                }
            };
            if !binds {
                continue;
            }
            return self.records(node, property).unwrap_or_default();
        }
        Vec::new()
    }

    /// `property` of every record in the list that `callback` is handed to.
    fn records(&self, callback: Node<'a>, property: &str) -> Option<Vec<String>> {
        let callee = field(self.code.parent(self.code.parent(callback)?)?, "function")?;
        let method = self.text(field(callee, "property")?);
        if !matches!(
            method,
            "find" | "filter" | "some" | "findIndex" | "findLast"
        ) {
            return None;
        }
        let list = self.followed(field(callee, "object")?)?;
        if list.kind() == "array" {
            let of = |record: Node<'a>| {
                self.children(unwrap_expr(record))
                    .into_iter()
                    .find_map(|pair| {
                        let key = self.text(field(pair, "key")?).trim_matches(['"', '\'']);
                        (key == property).then(|| self.literal(field(pair, "value")?))?
                    })
            };
            let records = self.children(list).into_iter().take(MAX_LISTED);
            return Some(records.filter_map(of).collect());
        }
        let Value::Array(list) = self.value(list) else {
            return None;
        };
        let records = list.items.iter().take(MAX_LISTED);
        let of = |item: &crate::interp::Item<'a>| {
            self.property(&item.value, property)
                .and_then(|value| self.single(&value))
        };
        Some(records.filter_map(of).collect())
    }

    /// A text that a regular expression matches as a whole or in part.
    pub fn matching(&self, node: Node<'a>) -> Option<String> {
        let node = self.followed(node)?;
        if node.kind() == "regex" {
            return self.matches(self.text(field(node, "pattern")?));
        }
        match self.value(node) {
            Value::Source(file, node, ..) if node.kind() == "regex" => {
                let pattern = field(node, "pattern")?;
                let files = self.interp.files;
                self.matches(files[file].source.get(pattern.byte_range())?)
            }
            _ => None,
        }
    }

    fn matches(&self, pattern: &str) -> Option<String> {
        self.steps
            .spend(100)
            .then(|| matching(pattern, self.steps))?
    }

    /// What a validator says of `prefix` and the fields under it.
    pub fn schema(&self, node: Node<'a>, prefix: &str, out: &mut dyn FnMut(&str, Rank, String)) {
        self.schema_within(node, prefix, out, DEPTH);
    }

    fn schema_within(
        &self,
        node: Node<'a>,
        prefix: &str,
        out: &mut dyn FnMut(&str, Rank, String),
        depth: u32,
    ) {
        let Some(depth) = depth.checked_sub(1).filter(|_| self.steps.spend(1)) else {
            return;
        };
        let mut at = self.local(node);
        if let Value::Source(file, node, scope, _) = self.value(at) {
            let (none, code) = (HashMap::new(), Code::default());
            let there = Reader {
                interp: self.interp,
                file,
                scope,
                locals: &none,
                code: &code,
                steps: self.steps,
            };
            return there.schema_within(node, prefix, out, depth);
        }
        // `z.string().min(3)`, from the last call to the first.
        let mut calls: Vec<(&str, Vec<Node<'a>>)> = Vec::new();
        while at.kind() == "call_expression" && calls.len() < 32 {
            let (Some(callee), Some(args)) = (field(at, "function"), field(at, "arguments")) else {
                break;
            };
            match (field(callee, "object"), field(callee, "property")) {
                (Some(object), Some(property)) => {
                    calls.push((self.text(property), self.children(args)));
                    at = unwrap_expr(object);
                }
                _ => {
                    // `body('page')` names the input, and is read by `validated`.
                    calls.push((self.text(callee), Vec::new()));
                    break;
                }
            }
        }
        // `Base.extend({ .. })`
        if at.kind() == "identifier" && matches!(self.value(at), Value::Source(..)) {
            self.schema_within(at, prefix, out, depth);
        }
        calls.reverse();
        let mut kind = None;
        let mut turned = false;
        for (method, args) in &calls {
            // `.not().isIn([..])` names what is refused.
            if *method == "not" && args.is_empty() {
                turned = true;
                continue;
            }
            // What changes the value first leaves the `not` to the next one that asks.
            if turned && is_sanitizer(method) {
                continue;
            }
            if std::mem::take(&mut turned) {
                continue;
            }
            let first = args.first().copied();
            match *method {
                "object" | "strictObject" | "looseObject" | "keys" | "extend" | "append" => {
                    let Some(shape) = first.map(|a| self.local(a)) else {
                        continue;
                    };
                    for pair in self.children(shape).into_iter().take(100) {
                        let (key, value) = match pair.kind() {
                            "shorthand_property_identifier" => (pair, pair),
                            _ => match (field(pair, "key"), field(pair, "value")) {
                                (Some(k), Some(v)) => (k, v),
                                _ => continue,
                            },
                        };
                        let key = self.text(key).trim_matches(['"', '\'']);
                        if prefix.len() + key.len() > MAX_NAME {
                            continue;
                        }
                        let name = match prefix {
                            "" => key.to_owned(),
                            _ => format!("{prefix}.{key}"),
                        };
                        self.schema_within(value, &name, out, depth);
                    }
                    return;
                }
                // An element is not the value of the input.
                "array" | "tuple" | "record" | "map" | "set" => return,
                _ => {}
            }
            let number_in = |node: Node<'a>| self.constants(node).first()?.parse::<i64>().ok();
            match *method {
                "enum" | "nativeEnum" | "valid" | "allow" | "oneOf" | "equal" | "equals"
                | "literal" | "isIn" => {
                    // Only the list itself; what follows is a message or an option.
                    let count = match *method {
                        "valid" | "allow" | "equal" => args.len(),
                        _ => 1,
                    };
                    for text in args.iter().take(count).flat_map(|a| self.constants(*a)) {
                        out(prefix, Rank::Listed, text);
                    }
                }
                "default" => {
                    for text in first.iter().flat_map(|a| self.constants(*a)).take(1) {
                        out(prefix, Rank::Default, text);
                    }
                }
                "regex" | "pattern" | "matches" => {
                    if let Some(text) = first.and_then(|a| self.matching(a)) {
                        out(prefix, Rank::Matched, text);
                    }
                }
                "number" | "int" | "isInt" | "isNumeric" | "isFloat" | "isDecimal" | "positive"
                | "integer" => {
                    let option = first.filter(|a| a.kind() == "object").and_then(|o| {
                        let pairs = self.children(o);
                        let limit = |name: &str| {
                            pairs.iter().find_map(|p| {
                                (self.text(field(*p, "key")?) == name)
                                    .then(|| number_in(field(*p, "value")?))?
                            })
                        };
                        limit("min").or_else(|| limit("max").map(|max| max.min(1)))
                    });
                    match (kind, option) {
                        (_, Some(n)) => kind = Some(Kind::Number(n)),
                        (Some(Kind::Number(_)), None) => {}
                        _ => kind = Some(Kind::Number(1)),
                    }
                }
                "min" | "gte" | "gt" | "max" | "lte" | "lt" | "length" | "isLength" => {
                    let Some(limit) = first.and_then(number_in) else {
                        continue;
                    };
                    let lower = matches!(*method, "min" | "gte" | "gt" | "length");
                    let limit = limit.saturating_add(match *method {
                        "gt" => 1,
                        "lt" => -1,
                        _ => 0,
                    });
                    kind = match kind {
                        Some(Kind::Number(n)) if lower => Some(Kind::Number(n.max(limit))),
                        Some(Kind::Number(n)) => Some(Kind::Number(n.min(limit))),
                        Some(Kind::Text(n)) if lower => Some(Kind::Text(n.max(limit))),
                        other => other,
                    };
                }
                "string" | "isString" if kind.is_none() => kind = Some(Kind::Text(1)),
                "email" | "isEmail" => kind = Some(Kind::Known(SHAPES[0])),
                "url" | "uri" | "isURL" => kind = Some(Kind::Known(SHAPES[1])),
                "uuid" | "guid" | "isUUID" => kind = Some(Kind::Known(SHAPES[2])),
                "boolean" | "isBoolean" => kind = Some(Kind::Known(SHAPES[3])),
                "date" | "isISO8601" | "isDate" => kind = Some(Kind::Known(SHAPES[4])),
                "datetime" => kind = Some(Kind::Known(SHAPES[5])),
                _ => {}
            }
        }
        match kind {
            Some(Kind::Number(n)) => out(prefix, Rank::Kind, n.to_string()),
            // One letter is not worth telling: only a length that is asked for.
            Some(Kind::Text(n)) if (2..=32).contains(&n) => {
                out(prefix, Rank::Kind, "a".repeat(n as usize));
            }
            Some(Kind::Known(text)) => out(prefix, Rank::Kind, text.to_owned()),
            _ => {}
        }
    }

    /// `body('role').isIn([..])` as middleware: the input it names, and its values.
    pub fn validated(
        &self,
        node: Node<'a>,
        out: &mut dyn FnMut(ParamLocation, &str, Rank, String),
    ) -> Option<()> {
        let mut root = unwrap_expr(node);
        while let Some(callee) = field(root, "function") {
            match field(callee, "object") {
                Some(object) if object.kind() == "call_expression" => root = object,
                _ => break,
            }
        }
        let callee = field(root, "function")?;
        let location = match self.text(field(callee, "property").unwrap_or(callee)) {
            "body" => ParamLocation::Body,
            "query" => ParamLocation::Query,
            "param" => ParamLocation::Path,
            "header" => ParamLocation::Header,
            _ => return None,
        };
        let name = self.literal(*named(field(root, "arguments")?).first()?)?;
        self.schema(node, "", &mut |field, rank, text| {
            if field.is_empty() {
                out(location, &name, rank, text);
            }
        });
        Some(())
    }
}

/// Methods of a chain that change the value instead of asking something of it.
fn is_sanitizer(method: &str) -> bool {
    matches!(
        method,
        "trim"
            | "ltrim"
            | "rtrim"
            | "escape"
            | "unescape"
            | "blacklist"
            | "whitelist"
            | "stripLow"
            | "normalizeEmail"
            | "customSanitizer"
            | "default"
            | "replace"
    ) || method.starts_with("to")
}

#[derive(Clone, Copy)]
enum Kind {
    Number(i64),
    Text(i64),
    Known(&'static str),
}

fn number(text: &str) -> Option<String> {
    let text = text.replace('_', "");
    let plain = text.bytes().all(|b| b.is_ascii_digit() || b == b'.');
    (plain && text.parse::<f64>().is_ok()).then_some(text)
}

/// A short text that `pattern` matches, checked against it. One that may start anywhere says
/// too little of the whole value.
fn matching(pattern: &str, steps: &Steps) -> Option<String> {
    if pattern.len() > 200 || !pattern.starts_with('^') {
        return None;
    }
    let hir = regex_syntax::parse(pattern).ok()?;
    let mut out = String::new();
    write_match(&hir, &mut out, steps)?;
    let limited = regex::RegexBuilder::new(pattern)
        .size_limit(1 << 18)
        .build()
        .ok()?;
    (!out.is_empty() && limited.is_match(&out)).then_some(out)
}

fn write_match(hir: &Hir, out: &mut String, steps: &Steps) -> Option<()> {
    // What is repeated may be nothing, so the length alone does not end it.
    if out.len() > MAX_LENGTH || !steps.spend(1) {
        return None;
    }
    match hir.kind() {
        HirKind::Empty | HirKind::Look(_) => {}
        HirKind::Literal(literal) => out.push_str(std::str::from_utf8(&literal.0).ok()?),
        HirKind::Class(Class::Unicode(class)) => {
            let holds = |c: char| {
                class
                    .ranges()
                    .iter()
                    .any(|r| r.start() <= c && c <= r.end())
            };
            let usual = "1aA"
                .chars()
                .chain('b'..='z')
                .chain('B'..='Z')
                .chain('0'..='9');
            let any = usual.chain('!'..='~').find(|c| holds(*c))?;
            out.push(any);
        }
        HirKind::Class(Class::Bytes(_)) => return None,
        HirKind::Repetition(repeated) => {
            // `.*` alone matches nothing at all, which is no use as a value.
            let times = match repeated.min {
                0 if repeated.max == Some(1) => 0,
                min => min.max(1),
            };
            for _ in 0..times {
                write_match(&repeated.sub, out, steps)?;
            }
        }
        HirKind::Capture(group) => write_match(&group.sub, out, steps)?,
        HirKind::Concat(parts) => parts
            .iter()
            .try_for_each(|part| write_match(part, out, steps))?,
        HirKind::Alternation(parts) => write_match(parts.first()?, out, steps)?,
    }
    Some(())
}

/// The whole number next to a limit that satisfies, or fails, `value <op> limit`.
pub(crate) fn beside(op: &str, limit: &str, holds: bool) -> Option<String> {
    let limit: i64 = limit.parse().ok()?;
    let value = match (op, holds) {
        (">", true) | ("<=", false) => limit.checked_add(1)?,
        ("<", true) | (">=", false) => limit.checked_sub(1)?,
        _ => limit,
    };
    (value >= 0).then(|| value.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_is_made_from_a_pattern() {
        for (pattern, text) in [
            (r"^\d+$", "1"),
            (r"^[a-z]{3}-\d{2}$", "aaa-11"),
            (r"^(asc|desc)$", "asc"),
            (r"^https?:\/\/", "http://"),
            (r"^[\w.+-]+@\w+\.com$", "1@1.com"),
        ] {
            let steps = Steps::new(1_000);
            assert_eq!(
                matching(pattern, &steps).as_deref(),
                Some(text),
                "{pattern}"
            );
        }
        // Not known to Rust's engine, or without end.
        assert_eq!(matching(r"^(?!admin)\w+$", &Steps::new(1_000)), None);
        assert_eq!(matching(r"^a{100000}$", &Steps::new(1_000)), None);
        assert_eq!(matching(r"solve/.*side", &Steps::new(1_000)), None);
    }

    #[test]
    fn secrets_are_told_by_their_look() {
        for text in [
            "tRy1H4rd3rN0thIng",
            "sk_live_1",
            "eyJhbGciOi",
            "0123456789abcdef0123",
            "<b>",
            "null",
            " ",
        ] {
            assert!(!is_plain(text), "{text}");
        }
        for text in [
            "wallet",
            "3f2504e0-4f89-41d3-9a0c-0305e82c3301",
            "https://example.com/Path1",
            "user1@Example.com",
        ] {
            assert!(is_plain(text), "{text}");
        }
    }
}
