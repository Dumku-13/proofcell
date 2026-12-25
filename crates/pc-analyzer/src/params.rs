//! Which request inputs a handler reads.

use crate::examples::{Basis, Examples, Rank, Reader, beside, is_id};
use crate::guards::{Code, Place};
use crate::interp::{
    ANY_FILE, FORM, Func, Interp, Item, MAX_NAME, MULTER, NAMES, NO_FILE, Value, field,
    is_function_kind, named, param_patterns, unwrap_expr,
};
use pc_core::{Param, ParamLocation};
use std::collections::HashMap;
use tree_sitter::Node;

/// How far a request object is followed into helper functions.
const FOLLOW: u32 = 2;
/// Inputs recorded for one endpoint.
const MAX_PARAMS: usize = 200;

/// What a local name stands for.
#[derive(Clone)]
enum Alias {
    Request,
    /// `req.body`, or `req.body.address` with `address` as the prefix.
    Part(ParamLocation, String),
}

/// One input: where it is, and its name.
type Input = (ParamLocation, String);

/// What is known of the multipart form a route takes, from the code that reads it.
#[derive(Default)]
pub(crate) struct Form {
    /// Set when the code reads an uploaded file, whatever its field is called.
    pub reads_file: bool,
    /// Upload middleware that the handler calls itself.
    called: Vec<(String, Option<(String, u32)>)>,
}

/// The file inputs of a route. `read` holds those the code reads by name (`req.files.x`);
/// upload middleware names them itself.
pub(crate) fn uploads(
    method: &str,
    items: &[&Item<'_>],
    form: Form,
    files: &[pc_js::SourceFile],
    read: &mut Vec<Param>,
) {
    let written = |item: &&Item<'_>| {
        let (id, node, _) = item.source?;
        let kind = match &item.value {
            Value::Package(value) => value.strip_prefix(FORM)?.to_owned(),
            // `const upload = multer()` written further down than the code that uses it.
            Value::Unknown => form_written(&files[id], unwrap_expr(node), |name| {
                declares_multer(&files[id], name)
            })?,
            _ => return None,
        };
        let line = node.start_position().row as u32 + 1;
        Some((kind, Some((files[id].path.clone(), line))))
    };
    // Put in front of every route, it says nothing about one that has no body.
    let middleware = items
        .iter()
        .filter_map(written)
        .filter(|_| !matches!(method, "GET" | "HEAD"));
    let found: Vec<_> = middleware.chain(form.called).collect();
    let mut names: Vec<(&str, &(String, u32))> = Vec::new();
    for (kind, at) in &found {
        if let (Some(list), Some(at)) = (kind.strip_prefix('='), at) {
            names.extend(list.split(NAMES).map(|name| (name, at)));
        }
    }
    let file = |name: &str, (file, line): &(String, u32)| Param {
        name: name.to_owned(),
        location: ParamLocation::File,
        file: file.clone(),
        line: *line,
        examples: vec![],
        form: false,
    };
    if !names.is_empty() {
        read.retain(|p| p.location != ParamLocation::File);
        for (name, at) in names {
            let known = read
                .iter()
                .any(|p| p.location == ParamLocation::File && p.name == name);
            if !known && name.len() <= MAX_NAME {
                read.push(file(name, at));
            }
        }
        return;
    }
    if read.iter().any(|p| p.location == ParamLocation::File) {
        return;
    }
    // A file is expected, but no field name can be read: one by the usual name.
    let any = found.iter().find(|(kind, _)| kind == ANY_FILE);
    let none = found.iter().any(|(kind, _)| kind == NO_FILE);
    let at = any.and_then(|(_, at)| at.clone());
    if let Some(at) = at {
        read.push(file("file", &at));
    } else if form.reads_file && !none {
        let first = items.first().and_then(|i| i.source);
        if let Some((id, node, _)) = first {
            let at = (files[id].path.clone(), node.start_position().row as u32 + 1);
            read.push(file("file", &at));
        }
    }
}

/// What `x.single('name')` and the like make, where `is_multer` says that `x` is multer's.
fn form_written(
    file: &pc_js::SourceFile,
    call: Node<'_>,
    is_multer: impl Fn(&str) -> bool,
) -> Option<String> {
    if call.kind() != "call_expression" {
        return None;
    }
    let callee = field(call, "function")?;
    let object = field(callee, "object")?;
    if !is_multer(file.source.get(object.byte_range())?) {
        return None;
    }
    let method = file.source.get(field(callee, "property")?.byte_range())?;
    let first = field(call, "arguments").and_then(|a| named(a).first().copied());
    let name = first.and_then(|a| pc_js::string_value(file, a));
    match method {
        "single" | "array" => Some(name.map_or(ANY_FILE.to_owned(), |name| format!("={name}"))),
        "none" => Some(NO_FILE.to_owned()),
        "fields" | "any" => Some(ANY_FILE.to_owned()),
        _ => None,
    }
}

/// Whether the file has `const name = multer(..)` at its top level.
fn declares_multer(file: &pc_js::SourceFile, name: &str) -> bool {
    let declarations = named(file.root())
        .into_iter()
        .map(|statement| field(statement, "declaration").unwrap_or(statement));
    declarations.flat_map(named).any(|declarator| {
        let text = |n: Node<'_>| file.source.get(n.byte_range()).unwrap_or_default();
        let made = field(declarator, "value").and_then(|v| field(unwrap_expr(v), "function"));
        field(declarator, "name").is_some_and(|n| text(n) == name)
            && made.is_some_and(|f| text(f) == "multer")
    })
}

/// Adds what `func` reads from the request. `budget` is the number of syntax nodes
/// that may still be read, shared by every handler.
pub(crate) fn collect<'a>(
    interp: &Interp<'a>,
    func: Func<'a>,
    out: &mut Vec<Param>,
    form: &mut Form,
    examples: &mut Examples<'a>,
    budget: &mut usize,
) {
    let patterns = param_patterns(func.node);
    let Some(first) = patterns.first() else {
        return;
    };
    let mut scan = Scan {
        interp,
        func,
        aliases: HashMap::new(),
        values: HashMap::new(),
        locals: HashMap::new(),
        code: Code::default(),
        out,
        form,
        examples,
        budget,
        follow: FOLLOW,
    };
    scan.bind(*first, &Alias::Request);
    scan.body();
}

/// Adds the values that validators in the chain (`body('role').isIn([..])`) name. The
/// functions of the chain, which may ask for the outcome, were read before.
pub(crate) fn validators<'a>(
    interp: &Interp<'a>,
    items: &[&Item<'a>],
    examples: &mut Examples<'a>,
) {
    let asked: Option<Vec<_>> = std::mem::take(&mut examples.asked).into_iter().collect();
    let asked = asked.filter(|places| !places.is_empty());
    let (locals, code) = (HashMap::new(), Code::default());
    let mut found = Vec::new();
    for item in items {
        if let Value::Source(file, node, scope, _) = item.value {
            let reader = Reader {
                interp,
                file,
                scope,
                locals: &locals,
                code: &code,
                steps: &examples.steps,
            };
            let registered = item
                .source
                .map(|(f, n, _)| (f, n.start_byte(), n.end_byte()));
            let mut spans = vec![(file, node.start_byte(), node.end_byte())];
            spans.extend(registered);
            let place = |spans| {
                Basis::of(Some(Place {
                    spans,
                    names: vec![],
                }))
            };
            let refused = asked.as_ref().map_or(Basis::Condition, |asked| {
                let answers = asked.iter().flat_map(|p| p.spans.clone());
                place(answers.chain(spans.clone()).collect())
            });
            let written = place(spans);
            reader.validated(node, &mut |location, name, rank, text| {
                let basis = Basis::validated(rank, &text, &written, &refused);
                found.push((location, name.to_owned(), rank, text, basis));
            });
        }
    }
    for (location, name, rank, text, basis) in found {
        examples.add((location, &name), rank, text, basis);
    }
}

fn location_of(property: &str) -> Option<ParamLocation> {
    match property {
        "query" => Some(ParamLocation::Query),
        "body" => Some(ParamLocation::Body),
        "headers" => Some(ParamLocation::Header),
        "cookies" | "signedCookies" => Some(ParamLocation::Cookie),
        "params" => Some(ParamLocation::Path),
        "files" => Some(ParamLocation::File),
        _ => None,
    }
}

/// `None` for a name too long to be a real input.
fn join(prefix: &str, name: &str) -> Option<String> {
    if prefix.len() + name.len() > MAX_NAME {
        None
    } else if prefix.is_empty() {
        Some(name.to_owned())
    } else {
        Some(format!("{prefix}.{name}"))
    }
}

struct Scan<'i, 'a, 'o> {
    interp: &'i Interp<'a>,
    func: Func<'a>,
    aliases: HashMap<&'a str, Alias>,
    /// Names that hold the value of one input: `const page = Number(req.query.page)`.
    values: HashMap<&'a str, Input>,
    /// What the names declared in the function stand for.
    locals: HashMap<&'a str, Node<'a>>,
    code: Code<'a>,
    out: &'o mut Vec<Param>,
    form: &'o mut Form,
    examples: &'o mut Examples<'a>,
    budget: &'o mut usize,
    follow: u32,
}

impl<'a> Scan<'_, 'a, '_> {
    fn text(&self, node: Node<'_>) -> &'a str {
        let files = self.interp.files;
        files[self.func.file]
            .source
            .get(node.byte_range())
            .unwrap_or_default()
    }

    fn add(&mut self, location: ParamLocation, mut name: &str, node: Node<'_>) {
        if location == ParamLocation::File {
            self.form.reads_file = true;
            // `req.files.avatar[0].path` is the field `avatar`; `req.files[0]` names none.
            name = name.split('.').next().unwrap_or_default();
            if name.bytes().all(|b| b.is_ascii_digit()) {
                return;
            }
        }
        if name.is_empty() || name.len() > MAX_NAME || self.out.len() >= MAX_PARAMS {
            return;
        }
        let name = if location == ParamLocation::Header {
            name.to_lowercase()
        } else {
            name.to_owned()
        };
        if self
            .out
            .iter()
            .any(|p| p.location == location && p.name == name)
        {
            return;
        }
        self.out.push(Param {
            name,
            location,
            file: self.interp.files[self.func.file].path.clone(),
            line: node.start_position().row as u32 + 1,
            examples: vec![],
            form: false,
        });
    }

    fn body(&mut self) {
        let Some(body) = field(self.func.node, "body") else {
            return;
        };
        if *self.budget == 0 {
            self.examples.closed = true;
            return;
        }
        let files = self.interp.files;
        let source = &files[self.func.file].source;
        let nodes = self.code.read(self.func.node, body, source);
        self.examples.closed |= self.code.too_large;
        *self.budget = self.budget.saturating_sub(nodes.len());
        for node in nodes {
            match node.kind() {
                "variable_declarator" => {
                    if let (Some(pattern), Some(value)) =
                        (field(node, "name"), field(node, "value"))
                    {
                        if pattern.kind() == "identifier" {
                            self.locals.insert(self.text(pattern), value);
                            if let Some(input) = self.input(value) {
                                self.keep(pattern, input);
                            }
                        }
                        if let Some(alias) = self.resolve(value) {
                            self.bind(pattern, &alias);
                        }
                    }
                }
                "assignment_expression" => {
                    if let (Some(left), Some(right)) = (field(node, "left"), field(node, "right"))
                        && left.kind() == "object_pattern"
                        && let Some(alias) = self.resolve(right)
                    {
                        self.bind(left, &alias);
                    }
                }
                "member_expression" | "subscript_expression" => {
                    self.single_file(node);
                    self.access(node);
                }
                "call_expression" => {
                    self.validation(node);
                    self.call(node);
                }
                _ => {}
            }
            self.example(node);
        }
    }

    /// Notes whether a failure in `validationResult(req)` is refused plainly.
    fn validation(&mut self, node: Node<'a>) {
        let callee = field(node, "function").map_or("", |f| self.text(f));
        if callee.rsplit('.').next() == Some("validationResult") {
            let place = self.reader().outcome(node, node);
            self.examples.asked.push(place);
        }
    }

    /// Notes that a name holds the value of an input.
    fn keep(&mut self, name: Node<'a>, input: Input) {
        let name = self.text(name);
        self.examples.is_kept_as(input.0, &input.1, name);
        self.values.insert(name, input);
    }

    /// The input whose value an expression is, as it was sent or converted.
    fn input(&self, node: Node<'a>) -> Option<Input> {
        let mut node = unwrap_expr(node);
        for _ in 0..16 {
            // `user + ':' + password` is neither of the two.
            if node.kind() == "binary_expression" {
                let either = matches!(field(node, "operator")?.kind(), "||" | "??");
                node = unwrap_expr(field(node, "left").filter(|_| either)?);
                continue;
            }
            if let Some(Alias::Part(location, name)) = self.resolve(node)
                && !name.is_empty()
            {
                return Some((location, name));
            }
            let inner = match node.kind() {
                "identifier" => return self.values.get(self.text(node)).cloned(),
                "unary_expression" if self.text(node).starts_with('+') => field(node, "argument")?,
                "call_expression" => {
                    let callee = field(node, "function")?;
                    match (field(callee, "object"), field(callee, "property")) {
                        (Some(object), Some(property)) => match self.text(property) {
                            "trim" | "toLowerCase" | "toUpperCase" | "toString" => object,
                            "parseInt" | "parseFloat" => self.argument(node)?,
                            "get" | "header"
                                if matches!(self.resolve(object), Some(Alias::Request)) =>
                            {
                                let source = &self.interp.files[self.func.file];
                                let name = pc_js::string_value(source, self.argument(node)?)?;
                                return Some((ParamLocation::Header, name));
                            }
                            _ => return None,
                        },
                        _ => match self.text(callee) {
                            "String" | "Number" | "parseInt" | "parseFloat" | "BigInt" => {
                                self.argument(node)?
                            }
                            _ => return None,
                        },
                    }
                }
                _ => return None,
            };
            node = unwrap_expr(inner);
        }
        None
    }

    fn argument(&self, call: Node<'a>) -> Option<Node<'a>> {
        named(field(call, "arguments")?).first().copied()
    }

    /// Notes the values that one piece of code says an input may have.
    fn example(&mut self, node: Node<'a>) {
        let of_interest = matches!(
            node.kind(),
            "binary_expression"
                | "switch_statement"
                | "subscript_expression"
                | "unary_expression"
                | "object_assignment_pattern"
                | "assignment_pattern"
                | "call_expression"
        );
        if !of_interest || self.code.too_large || !self.examples.steps.spend(1) {
            return;
        }
        let mut found = Vec::new();
        self.examples_in(node, &mut found);
        for ((location, name), rank, text, basis) in found {
            self.examples.add((location, &name), rank, text, basis);
        }
    }

    fn reader(&self) -> Reader<'_, 'a> {
        Reader {
            interp: self.interp,
            file: self.func.file,
            scope: self.func.scope,
            locals: &self.locals,
            code: &self.code,
            steps: &self.examples.steps,
        }
    }

    fn examples_in(
        &self,
        node: Node<'a>,
        found: &mut Vec<(Input, Rank, String, Basis<'a>)>,
    ) -> Option<()> {
        let reader = self.reader();
        // Whether `node` is to be true, and how sure that makes of its values.
        let wanted = || {
            let (holds, sure) = reader.wanted(node)?;
            Some((holds, if sure { Rank::Listed } else { Rank::Compared }))
        };
        // What a table has an entry for. If ids are looked up in it, those are its keys.
        let entry = |input: &Input| match is_id(&input.1) {
            true => Rank::Stored,
            false => Rank::Compared,
        };
        let mut put = |input: &Input, rank, texts: Vec<String>, basis: Basis<'a>| {
            let texts = texts.into_iter();
            found.extend(texts.map(|text| (input.clone(), rank, text, basis.clone())));
        };
        let default = |value| Basis::of(Some(reader.place(&[node], value)));
        let no = Basis::Condition;
        match node.kind() {
            "binary_expression" => {
                let (left, right) = (field(node, "left")?, field(node, "right")?);
                let op = field(node, "operator")?.kind();
                match op {
                    "||" | "??" => {
                        let input = self.input(left)?;
                        let texts = reader.constants(right);
                        put(&input, Rank::Default, texts, default(right));
                    }
                    "in" => {
                        let (true, rank) = wanted()? else {
                            return None;
                        };
                        put(&self.input(left)?, rank, reader.constants(right), no);
                    }
                    "===" | "==" | "!==" | "!=" => {
                        let (input, other) = match self.input(left) {
                            Some(input) => (input, right),
                            None => (self.input(right)?, left),
                        };
                        let (rank, looked_up) = reader.looked_up(other);
                        if !looked_up.is_empty() {
                            let place = (rank == Rank::Stored).then(|| reader.record(node));
                            put(&input, rank, looked_up, Basis::of(place.flatten()));
                            return None;
                        }
                        let (holds, rank) = wanted()?;
                        if holds == op.starts_with('=') {
                            let texts = reader.constants(other);
                            put(&input, rank, texts, Basis::of(reader.refusal(node, other)));
                        }
                    }
                    "<" | "<=" | ">" | ">=" => {
                        let (input, other, op) = match self.input(left) {
                            Some(input) => (input, right, op),
                            None => {
                                let turned = match op {
                                    "<" => ">",
                                    "<=" => ">=",
                                    ">" => "<",
                                    _ => "<=",
                                };
                                (self.input(right)?, left, turned)
                            }
                        };
                        let limit = reader.constants(other);
                        let (holds, _) = wanted()?;
                        let value = beside(op, limit.first()?, holds);
                        put(&input, Rank::Kind, value.into_iter().collect(), no);
                    }
                    _ => {}
                }
            }
            "switch_statement" => {
                let input = self.input(field(node, "value")?)?;
                for value in reader.accepted_cases(node) {
                    put(&input, Rank::Compared, reader.constants(value), no.clone());
                }
            }
            // `COLUMNS[req.query.sort]`
            "subscript_expression" => {
                let input = self.input(field(node, "index")?)?;
                let table = field(node, "object")?;
                if self.resolve(table).is_none() && !reader.is_written(node) {
                    put(&input, entry(&input), reader.keys(table), no);
                }
            }
            "unary_expression" if self.text(node).starts_with('+') => {
                put(
                    &self.input(node)?,
                    Rank::Kind,
                    vec!["1".to_owned()],
                    Basis::Free,
                );
            }
            // `{ page = 1 }` and `{ page: p = 1 }`
            "object_assignment_pattern" | "assignment_pattern" => {
                let name = field(node, "left")?;
                let Some(Alias::Part(location, name)) = self.aliases.get(self.text(name)) else {
                    return None;
                };
                let value = field(node, "right")?;
                let input = (*location, name.clone());
                put(
                    &input,
                    Rank::Default,
                    reader.constants(value),
                    default(value),
                );
            }
            "call_expression" => {
                let callee = field(node, "function")?;
                let first = self.argument(node);
                let Some(property) = field(callee, "property") else {
                    if matches!(self.text(callee), "Number" | "parseInt" | "parseFloat") {
                        let input = self.input(first?)?;
                        put(&input, Rank::Kind, vec!["1".to_owned()], Basis::Free);
                    }
                    return None;
                };
                let object = field(callee, "object")?;
                match self.text(property) {
                    "includes" | "has" | "hasOwnProperty" | "hasOwn" | "test" | "match"
                    | "startsWith" | "endsWith" => {
                        let (true, rank) = wanted()? else {
                            return None;
                        };
                        match self.text(property) {
                            "includes" | "has" | "hasOwnProperty"
                                if self.input(object).is_none() =>
                            {
                                let place = (self.text(property) == "includes")
                                    .then(|| reader.refusal(node, object));
                                let basis = Basis::of(place.flatten());
                                put(&self.input(first?)?, rank, reader.constants(object), basis);
                            }
                            "hasOwn" => {
                                let args = named(field(node, "arguments")?);
                                let input = self.input(*args.get(1)?)?;
                                put(&input, rank, reader.keys(first?), no);
                            }
                            "test" => {
                                let text = reader.matching(object).into_iter().collect();
                                put(&self.input(first?)?, rank, text, no);
                            }
                            "match" => {
                                let text = reader.matching(first?).into_iter().collect();
                                put(&self.input(object)?, rank, text, no);
                            }
                            // The value holds the text.
                            _ => put(&self.input(object)?, rank, reader.constants(first?), no),
                        }
                    }
                    "parseInt" | "parseFloat" | "isInteger" if self.text(object) == "Number" => {
                        let input = self.input(first?)?;
                        put(&input, Rank::Kind, vec!["1".to_owned()], Basis::Free);
                    }
                    // `USERS.get(id)`
                    "get" => {
                        let input = self.input(first?)?;
                        put(&input, entry(&input), reader.constants(object), no);
                    }
                    "parse" | "safeParse" | "parseAsync" | "safeParseAsync" | "validate"
                    | "validateAsync" | "validateSync" => {
                        let Some(Alias::Part(location, prefix)) = self.resolve(first?) else {
                            return None;
                        };
                        let written = default(object);
                        let refused = Basis::of(reader.outcome(node, object));
                        reader.schema(object, &prefix, &mut |name, rank, text| {
                            let basis = Basis::validated(rank, &text, &written, &refused);
                            put(&(location, name.to_owned()), rank, vec![text], basis);
                        });
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        Some(())
    }

    /// `req.file`, which an upload middleware sets. Its field is named by the middleware.
    fn single_file(&mut self, node: Node<'a>) {
        let of_request =
            field(node, "object").is_some_and(|o| matches!(self.resolve(o), Some(Alias::Request)));
        if of_request && self.key(node).is_some_and(|k| k == "file") {
            self.form.reads_file = true;
        }
    }

    /// `upload.single('x')(req, res, next)` and the like, and the hand-written readers of a
    /// form: `form.parse(req, (err, fields, files) => ..)` and `parser.on('file', ..)`.
    /// Returns whether it is one.
    fn reads_form(&mut self, node: Node<'a>, callee: Node<'a>, args: &[Node<'a>]) -> bool {
        let source = &self.interp.files[self.func.file];
        let text = |n: Option<&Node<'a>>| n.and_then(|a| pc_js::string_value(source, *a));
        let member = (field(callee, "object"), field(callee, "property"));
        if let (Some(_), Some(property)) = member
            && self.text(property) == "on"
            && text(args.first()).is_some_and(|event| event == "file")
        {
            self.form.reads_file = true;
            return true;
        }
        let takes_request = args
            .first()
            .is_some_and(|a| matches!(self.resolve(*a), Some(Alias::Request)));
        if !takes_request {
            return false;
        }
        if let (Some(_), Some(property)) = member
            && self.text(property) == "parse"
            && let Some(done) = args.get(1)
            && is_function_kind(done.kind())
            && let [_, fields, files] = param_patterns(*done)[..]
        {
            self.bind(fields, &Alias::Part(ParamLocation::Body, String::new()));
            self.bind(files, &Alias::Part(ParamLocation::File, String::new()));
            self.form.reads_file = true;
            return true;
        }
        let at = Some((source.path.clone(), node.start_position().row as u32 + 1));
        let kept = match callee.kind() {
            "identifier" => match self.interp.lookup(self.func.scope, self.text(callee)) {
                Value::Package(p) => p.strip_prefix(FORM).map(str::to_owned),
                _ => None,
            },
            // Made where it is called.
            "call_expression" => {
                let made = field(callee, "function");
                let of_multer = made.and_then(|f| field(f, "object")).is_some_and(|o| {
                    let value = self.interp.lookup(self.func.scope, self.text(o));
                    matches!(value, Value::Package(p) if &*p == MULTER)
                });
                let first = field(callee, "arguments").and_then(|a| named(a).first().copied());
                let method = made.and_then(|f| field(f, "property"));
                let method = method.map_or("", |p| self.text(p));
                of_multer.then(|| match (method, text(first.as_ref())) {
                    ("single" | "array", Some(name)) => format!("={name}"),
                    ("none", _) => NO_FILE.to_owned(),
                    _ => ANY_FILE.to_owned(),
                })
            }
            _ => None,
        };
        let is_form = kept.is_some();
        self.form.called.extend(kept.map(|kind| (kind, at)));
        is_form
    }

    /// Whether a call may hand the request itself to code that is not read.
    fn loses_request(&self, callee: Node<'a>, args: &[Node<'a>]) -> bool {
        let is_request = |node: Node<'a>| matches!(self.resolve(node), Some(Alias::Request));
        let hands = |arg: &Node<'a>| match arg.kind() {
            "object" => named(*arg).into_iter().any(|part| {
                let kept = self.aliases.get(self.text(part));
                matches!(kept, Some(Alias::Request)) || field(part, "value").is_some_and(is_request)
            }),
            _ => is_request(*arg),
        };
        let name = self.text(callee);
        let harmless = matches!(
            name.rsplit('.').next(),
            Some("validationResult" | "matchedData")
        ) || name.starts_with("console.")
            || name.starts_with("Object.");
        let read = |func: Func<'a>| self.follow > 0 && is_function_kind(func.node.kind());
        args.iter().any(hands) && !harmless && !self.callee(callee).is_some_and(read)
    }

    /// What an expression refers to, if it is the request or a part of it.
    fn resolve(&self, node: Node<'a>) -> Option<Alias> {
        self.resolve_within(node, 32)
    }

    fn resolve_within(&self, node: Node<'a>, depth: u32) -> Option<Alias> {
        let depth = depth.checked_sub(1)?;
        let node = unwrap_expr(node);
        match node.kind() {
            "identifier" => self.aliases.get(self.text(node)).cloned(),
            "member_expression" | "subscript_expression" => {
                let object = self.resolve_within(field(node, "object")?, depth)?;
                let name = self.key(node)?;
                match object {
                    Alias::Request => location_of(&name).map(|l| Alias::Part(l, String::new())),
                    Alias::Part(l, prefix) => Some(Alias::Part(l, join(&prefix, &name)?)),
                }
            }
            // `req.body || {}` and `req.body && req.body.user`
            "binary_expression" => match field(node, "operator")?.kind() {
                "||" | "??" => self.resolve_within(field(node, "left")?, depth),
                "&&" => self.resolve_within(field(node, "right")?, depth),
                _ => None,
            },
            _ => None,
        }
    }

    fn key(&self, node: Node<'a>) -> Option<String> {
        if let Some(property) = field(node, "property") {
            return Some(self.text(property).to_owned());
        }
        let index = field(node, "index")?;
        pc_js::string_value(&self.interp.files[self.func.file], index)
    }

    /// Records the longest member chain that starts at the request.
    fn access(&mut self, node: Node<'a>) {
        let Some(parent) = self.code.parent(node) else {
            return;
        };
        // An inner link of a longer chain is handled with the chain.
        if matches!(parent.kind(), "member_expression" | "subscript_expression")
            && field(parent, "object") == Some(node)
            && self.key(parent).is_some_and(|k| !is_builtin_member(&k))
            && !self.is_callee(parent)
        {
            return;
        }
        let mut target = node;
        // `req.body.name.trim()` reads `name`; `.length` is not an input.
        while let Some(object) = field(target, "object") {
            let builtin = self.key(target).is_some_and(|k| is_builtin_member(&k));
            if self.is_callee(target) || builtin {
                target = unwrap_expr(object);
            } else {
                break;
            }
        }
        if let Some(Alias::Part(location, name)) = self.resolve(target) {
            self.add(location, &name, node);
        }
    }

    fn call(&mut self, node: Node<'a>) {
        let (Some(callee), Some(arguments)) = (field(node, "function"), field(node, "arguments"))
        else {
            return;
        };
        let args = named(arguments);
        // `req.get('x')` and `req.header('x')`
        if callee.kind() == "member_expression"
            && let (Some(object), Some(property)) =
                (field(callee, "object"), field(callee, "property"))
            && matches!(self.text(property), "get" | "header")
            && matches!(self.resolve(object), Some(Alias::Request))
        {
            if let Some(name) = args
                .first()
                .and_then(|a| pc_js::string_value(&self.interp.files[self.func.file], *a))
            {
                self.add(ParamLocation::Header, &name, node);
            }
            return;
        }
        let is_form = self.reads_form(node, callee, &args);
        self.examples.closed |= !is_form && self.loses_request(callee, &args);
        if self.follow == 0 {
            return;
        }
        let passed: Vec<(usize, Alias)> = args
            .iter()
            .enumerate()
            .filter_map(|(i, a)| Some((i, self.resolve(*a)?)))
            .collect();
        let values: Vec<(usize, Input)> = args
            .iter()
            .enumerate()
            .filter_map(|(i, a)| Some((i, self.input(*a)?)))
            .collect();
        if passed.is_empty() && values.is_empty() {
            return;
        }
        let Some(target) = self.callee(callee) else {
            return;
        };
        if target.node.id() == self.func.node.id() || !is_function_kind(target.node.kind()) {
            return;
        }
        let patterns = param_patterns(target.node);
        let decided = self.reader().decided(node);
        let mut scan = Scan {
            interp: self.interp,
            func: target,
            aliases: HashMap::new(),
            values: HashMap::new(),
            locals: HashMap::new(),
            code: Code::called(decided),
            out: self.out,
            form: self.form,
            examples: self.examples,
            budget: self.budget,
            follow: self.follow - 1,
        };
        for (i, alias) in &passed {
            if let Some(pattern) = patterns.get(*i) {
                scan.bind(*pattern, alias);
            }
        }
        for (i, input) in values {
            if let Some(name) = patterns.get(i).filter(|p| p.kind() == "identifier") {
                scan.keep(*name, input);
            }
        }
        scan.body();
    }

    fn is_callee(&self, node: Node<'a>) -> bool {
        let parent = self.code.parent(node);
        parent.is_some_and(|p| p.kind() == "call_expression" && field(p, "function") == Some(node))
    }

    /// The function behind a name, seen from the scope the handler was defined in.
    fn callee(&self, node: Node<'a>) -> Option<Func<'a>> {
        let value = match node.kind() {
            "identifier" => self.interp.lookup(self.func.scope, self.text(node)),
            "member_expression" => {
                let object = field(node, "object")?;
                let property = self.text(field(node, "property")?);
                let object = match object.kind() {
                    "identifier" => self.interp.lookup(self.func.scope, self.text(object)),
                    "this" => Value::Obj(self.func.this?),
                    _ => return None,
                };
                match object {
                    Value::Obj(id) => match &self.interp.objects[id] {
                        crate::interp::Object::Plain(map) => map.get(property)?.clone(),
                        _ => return None,
                    },
                    _ => return None,
                }
            }
            _ => return None,
        };
        match value {
            Value::Func(f) => Some(f),
            _ => None,
        }
    }

    fn bind(&mut self, pattern: Node<'a>, alias: &Alias) {
        self.bind_within(pattern, alias, 16);
    }

    fn bind_within(&mut self, pattern: Node<'a>, alias: &Alias, depth: u32) {
        let Some(depth) = depth.checked_sub(1) else {
            return;
        };
        match pattern.kind() {
            "identifier" | "shorthand_property_identifier_pattern" => {
                if let Alias::Part(location, name) = alias {
                    self.examples
                        .is_kept_as(*location, name, self.text(pattern));
                }
                self.aliases.insert(self.text(pattern), alias.clone());
            }
            "object_pattern" => {
                for part in named(pattern) {
                    let (key, target) = match part.kind() {
                        "shorthand_property_identifier_pattern" => (self.text(part), part),
                        "pair_pattern" => match (field(part, "key"), field(part, "value")) {
                            (Some(k), Some(v)) => (self.text(k).trim_matches(['"', '\'']), v),
                            _ => continue,
                        },
                        "object_assignment_pattern" => match field(part, "left") {
                            Some(left) => (self.text(left), left),
                            None => continue,
                        },
                        _ => continue,
                    };
                    if matches!(alias, Alias::Request) && key == "file" {
                        self.form.reads_file = true;
                    }
                    let inner = match alias {
                        Alias::Request => match location_of(key) {
                            Some(l) => Alias::Part(l, String::new()),
                            None => continue,
                        },
                        Alias::Part(l, prefix) => {
                            let Some(name) = join(prefix, key) else {
                                continue;
                            };
                            // A nested pattern names deeper fields instead.
                            let nested = matches!(target.kind(), "object_pattern");
                            if !nested {
                                self.add(*l, &name, part);
                            }
                            Alias::Part(*l, name)
                        }
                    };
                    let target = match target.kind() {
                        "assignment_pattern" => field(target, "left").unwrap_or(target),
                        _ => target,
                    };
                    self.bind_within(target, &inner, depth);
                }
            }
            "assignment_pattern" => {
                if let Some(left) = field(pattern, "left") {
                    self.bind_within(left, alias, depth);
                }
            }
            _ => {}
        }
    }
}

fn is_builtin_member(name: &str) -> bool {
    matches!(name, "length" | "toString" | "constructor" | "prototype")
}
