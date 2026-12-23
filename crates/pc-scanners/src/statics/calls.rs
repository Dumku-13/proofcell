//! Calls: which are dangerous, which make input safe, and how values pass
//! through project functions and callbacks.

use super::taint::{Dangerous, Engine, Frame, Hit, first_named, is_function, stringified};
use super::value::{Env, Kind, Module, Taint, Val, class, join};
use pc_js::string_value;
use regex::Regex;
use std::sync::LazyLock;
use tree_sitter::Node;

fn rx(pattern: &str) -> Regex {
    // Constant patterns, all built by the tests.
    #[allow(clippy::unwrap_used)]
    Regex::new(pattern).unwrap()
}

static DB_LIKE: LazyLock<Regex> = LazyLock::new(|| {
    rx(
        r"(?i)(^|\.)(db|database|conn|connection|client|pool|sql|knex|sequelize|prisma|trx|sqlite|mysql|pg)\w*(\(.*\))?$|(?i)(db|database|connection|pool)$",
    )
});

static SQL_TEXT: LazyLock<Regex> = LazyLock::new(|| {
    rx(
        r"(?i)\b(select\b.+\bfrom|insert\s+into|update\s+\w+\s+set|delete\s+from|where\s+\w+\s*(=|like)|order\s+by)\b",
    )
});

static HTML_ESCAPER: LazyLock<Regex> =
    LazyLock::new(|| rx(r"(?i)(escape_?html|html_?escape|encode_?html|sanitize_?html|^escape$)"));

/// `import ... from '<pkg>'` or `require('<pkg>')` for a SQL-only query
/// builder: no official MongoDB connector, unlike Sequelize's and
/// TypeORM's own (`mongodb: true`/`type: "mongodb"` data sources), so
/// neither is in this list even though their relational use shares
/// `find`/`findOne`'s names with MongoDB-style drivers, where a value's
/// own operator-like shape (`$ne`, `$gt`, ...) means nothing: it is simply
/// compared as a string or rejected by the column's type.
static SQL_ORM_IMPORT: LazyLock<Regex> =
    LazyLock::new(|| rx(r#"(?:from|require\()\s*['"]knex['"]"#));

/// `import ... from '<pkg>'` or `require('<pkg>')` for a MongoDB-style
/// driver. A file importing one of these, even alongside a SQL-only query
/// builder's own import, keeps `static.nosqli` live: the two models in it
/// are not necessarily the same one, and this scanner cannot yet trace a
/// call's receiver back to which import defined it.
static NOSQL_DRIVER_IMPORT: LazyLock<Regex> =
    LazyLock::new(|| rx(r#"(?:from|require\()\s*['"](mongodb|mongoose)['"]"#));

/// `import ... from '<pkg>'` or `require('<pkg>')` for Prisma, which --
/// unlike Sequelize and TypeORM's own relational-only `where` convention
/// this scanner trusts by shape alone below -- can itself target MongoDB,
/// where `where`'s value can matter.
static PRISMA_IMPORT: LazyLock<Regex> =
    LazyLock::new(|| rx(r#"(?:from|require\()\s*['"](@prisma/client|prisma)['"]"#));

pub(crate) fn is_sql_orm_file(source: &str) -> bool {
    SQL_ORM_IMPORT.is_match(source)
        && !NOSQL_DRIVER_IMPORT.is_match(source)
        && !PRISMA_IMPORT.is_match(source)
}

pub(crate) fn is_prisma_file(source: &str) -> bool {
    PRISMA_IMPORT.is_match(source)
}

/// `{ where: {...} }` with no `$`-prefixed sibling key, Sequelize's and
/// TypeORM's own convention for a query's condition -- never a
/// MongoDB-style operator object, which is given as the whole argument,
/// not nested under a `where` key. The sibling check is because this is
/// still only a name-based heuristic, not a trace of the receiver back to
/// an actual ORM model: a `$`-prefixed key sitting next to `where` is not
/// a shape either ORM's own options object ever has, so it is treated as
/// a sign this might not be their call after all, and kept flagged. Never
/// trusted in a file that imports Prisma, which also uses this convention
/// but, unlike Sequelize and TypeORM, can itself target MongoDB.
fn has_where_key(val: &Val) -> bool {
    // `include: [Model]`, a join, is their convention too.
    let joins = |v: &Val| matches!(v.kind, Kind::Array);
    matches!(&val.kind, Kind::Object(map) if (map.contains_key("where") || map.get("include").is_some_and(joins))
        && !map.keys().any(|k| k.starts_with('$')))
}

const NOSQL_METHODS: [&str; 11] = [
    "find",
    "findOne",
    "findOneAndUpdate",
    "findOneAndDelete",
    "findMany",
    "updateOne",
    "updateMany",
    "deleteOne",
    "deleteMany",
    "countDocuments",
    "where",
];

const FS_METHODS: [&str; 22] = [
    "readFile",
    "readFileSync",
    "writeFile",
    "writeFileSync",
    "appendFile",
    "appendFileSync",
    "createReadStream",
    "createWriteStream",
    "unlink",
    "unlinkSync",
    "readdir",
    "readdirSync",
    "stat",
    "statSync",
    "open",
    "openSync",
    "rm",
    "rmSync",
    "access",
    "rename",
    "copyFile",
    "mkdir",
];

struct Args<'t> {
    nodes: Vec<Node<'t>>,
    values: Vec<Val<'t>>,
}

impl<'t> Args<'t> {
    fn get(&self, index: usize) -> Val<'t> {
        self.values.get(index).cloned().unwrap_or_default()
    }

    fn all_taint(&self) -> Option<Taint> {
        self.values
            .iter()
            .fold(None, |acc, v| join(acc, v.taint.clone()))
    }
}

/// An allow-list anchored at both ends, which input cannot slip past.
fn anchored(pattern: &str) -> bool {
    pattern.starts_with('^')
        && pattern.ends_with('$')
        && !pattern.contains(".*")
        && !pattern.contains(".+")
}

/// What a `replace` with this regex makes safe.
fn replacement_cleans(pattern: &str, replacement: &str) -> u16 {
    if let Some(body) = pattern.strip_prefix("[^") {
        // Keeping only listed characters.
        let body = body.split(']').next().unwrap_or_default();
        let letters_only = replacement.is_empty()
            && !body.contains(['/', '.', '\\', '\'', '"', '<', ';', '$', '|', '&', '`', ':']);
        return if letters_only { class::ALL } else { 0 };
    }
    if pattern.starts_with('[') && pattern.contains('<') {
        return class::HTML;
    }
    if pattern.contains("*+?") || pattern.contains("+?^$") {
        return class::REGEX;
    }
    0
}

impl<'t> Engine<'t> {
    /// Records request input reaching a dangerous call.
    fn sink(&mut self, bit: u16, what: &str, value: &Val<'t>, node: Node<'t>, frame: &Frame<'t>) {
        let Some(taint) = &value.taint else { return };
        if taint.bits & bit == 0 {
            return;
        }
        let step = self.step(frame.file, node, format!("reaches {what}"));
        let mut trace = taint.steps.clone();
        if trace
            .last()
            .is_some_and(|s| s.file == step.file && s.line == step.line)
        {
            if let Some(last) = trace.last_mut() {
                last.note = format!("{}, {}", last.note, step.note);
            }
        } else {
            trace.push(step.clone());
        }
        self.hits
            .entry((
                step.file.clone(),
                step.line,
                bit,
                trace.first().map(|s| (s.file.clone(), s.line)),
            ))
            .or_insert(Hit {
                class: bit,
                file: step.file,
                line: step.line,
                code: step.code,
                source: taint.source.clone(),
                trace,
            });
    }

    fn dangerous(&mut self, what: &'static str, node: Node<'t>, frame: &Frame<'t>) {
        let step = self.step(frame.file, node, "");
        self.dangerous
            .entry((step.file.clone(), step.line))
            .or_insert(Dangerous {
                what,
                file: step.file,
                line: step.line,
                code: step.code,
            });
    }

    /// Passes taint through a call that neither cleans nor consumes it.
    fn carried(
        &self,
        taint: Option<Taint>,
        node: Node<'t>,
        frame: &Frame<'t>,
        note: &str,
    ) -> Val<'t> {
        let mut value = Val::tainted(taint);
        if value.taint.is_some() {
            let step = self.step(frame.file, node, note.to_owned());
            if let Some(t) = &mut value.taint {
                t.step(step);
                t.container = false;
            }
        }
        value
    }

    /// Walks an inline callback, giving its first parameters the given values.
    fn callback(
        &mut self,
        function: &Val<'t>,
        env: &Env<'t>,
        given: &[Val<'t>],
        frame: &Frame<'t>,
    ) -> Val<'t> {
        let Kind::Func(file, node) = function.kind else {
            return Val::default();
        };
        let closure = (file == frame.file).then_some(env);
        let closure = match closure {
            Some(env) => env.clone(),
            None => self.module_env(file),
        };
        self.run_function(file, node, closure, given, frame.depth + 1)
    }

    pub fn call(&mut self, node: Node<'t>, env: &mut Env<'t>, frame: &mut Frame<'t>) -> Val<'t> {
        let file = self.file(frame.file);
        let Some(callee) = node.child_by_field_name("function") else {
            return Val::default();
        };
        let Some(arguments) = node.child_by_field_name("arguments") else {
            return Val::default();
        };
        if arguments.kind() == "template_string" {
            // A tagged template hands the values over separately, like parameters.
            let value = self.eval(arguments, env, frame);
            let tag = file.text(callee);
            if tag.ends_with("Unsafe") {
                self.sink(class::SQL, "an unsafe SQL statement", &value, node, frame);
            }
            return Val::default();
        }
        let nodes: Vec<Node<'t>> = arguments
            .named_children(&mut arguments.walk())
            .filter(|c| c.kind() != "comment")
            .collect();
        let values: Vec<Val<'t>> = nodes.iter().map(|n| self.eval(*n, env, frame)).collect();
        let args = Args { nodes, values };

        if callee.kind() == "member_expression"
            && let (Some(object), Some(property)) = (
                callee.child_by_field_name("object"),
                callee.child_by_field_name("property"),
            )
        {
            let receiver = self.eval(object, env, frame);
            let method = file.text(property);
            let result = self.method_call(node, object, &receiver, method, &args, env, frame);
            return result;
        }

        let target = self.eval(callee, env, frame);
        let name = file.text(callee);
        match &target.kind {
            Kind::Func(f, function) => {
                let (f, function) = (*f, *function);
                self.user_call(node, f, function, name, &args, env, frame)
            }
            Kind::Member(package, member) => {
                let (package, member) = (package.clone(), member.clone());
                self.package_call(node, &package, &member, &args, env, frame)
            }
            Kind::Module(Module::Named(package)) => {
                let package = package.clone();
                self.package_call(node, &package, "", &args, env, frame)
            }
            _ => self.global_call(node, name, &args, env, frame),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn user_call(
        &mut self,
        node: Node<'t>,
        file: usize,
        function: Node<'t>,
        name: &str,
        args: &Args<'t>,
        env: &Env<'t>,
        frame: &Frame<'t>,
    ) -> Val<'t> {
        let interesting = args.values.iter().any(|a| {
            a.taint.is_some()
                || matches!(
                    a.kind,
                    Kind::Request | Kind::Response { .. } | Kind::Func(..)
                )
        });
        if !interesting {
            return Val::default();
        }
        let step_note = format!("passed to `{name}`");
        let passed: Vec<Val<'t>> = args
            .values
            .iter()
            .map(|a| {
                let mut a = a.clone();
                if a.taint.is_some() {
                    let step = self.step(frame.file, node, step_note.clone());
                    if let Some(t) = &mut a.taint {
                        t.step(step);
                    }
                }
                a
            })
            .collect();
        let closure = (file == frame.file).then_some(env);
        self.call_function(file, function, closure, passed, frame.depth + 1)
    }

    #[allow(clippy::too_many_arguments)]
    fn method_call(
        &mut self,
        node: Node<'t>,
        object: Node<'t>,
        receiver: &Val<'t>,
        method: &str,
        args: &Args<'t>,
        env: &mut Env<'t>,
        frame: &mut Frame<'t>,
    ) -> Val<'t> {
        let file = self.file(frame.file);
        let object_text = file.text(object);

        match &receiver.kind {
            Kind::Module(Module::Named(package)) => {
                let package = package.clone();
                return self.package_call(node, &package, method, args, env, frame);
            }
            Kind::Member(package, member) => {
                let (package, member) = (package.clone(), format!("{member}.{method}"));
                return self.package_call(node, &package, &member, args, env, frame);
            }
            Kind::Module(Module::File(index)) => {
                let found = self.export(*index, method);
                if let Kind::Func(f, function) = found.kind {
                    return self.user_call(node, f, function, method, args, env, frame);
                }
            }
            Kind::Object(map) => {
                if let Some(Val {
                    kind: Kind::Func(f, function),
                    ..
                }) = map.get(method)
                {
                    let (f, function) = (*f, *function);
                    return self.user_call(node, f, function, method, args, env, frame);
                }
            }
            Kind::Response { safe_type } => {
                let safe_type = *safe_type;
                return self.response_call(node, object, method, safe_type, args, env, frame);
            }
            Kind::Request => {
                return match method {
                    "get" | "header" | "param" => {
                        let name = args.get(0).text().to_owned();
                        let header = self.property(receiver, "headers", node, env, frame.file);
                        let mut value = header;
                        if let Some(t) = &mut value.taint {
                            t.container = false;
                            t.source = name;
                        }
                        value
                    }
                    _ => Val::default(),
                };
            }
            _ => {}
        }

        match object_text {
            "Math" | "Number" | "Date" | "crypto" => return Val::default(),
            "JSON" => {
                let mut value = self.carried(args.get(0).taint, node, frame, "passed through JSON");
                if let Some(t) = &mut value.taint {
                    if method == "parse" {
                        t.bits |= class::NOSQL;
                    } else {
                        t.bits &= !class::NOSQL;
                    }
                }
                return value;
            }
            // `Object.keys()`/`values()`/`entries()` all conservatively
            // carry the object's own taint. A tempting optimisation --
            // treating an object literal's *keys* as always safe, since
            // they are fixed by the source text and not by its values --
            // turns out not to be sound either: a spread of something not
            // itself a literal (`{...req.body}`) or a computed key
            // (`{[req.query.k]: v}`) can each add a key the attacker
            // chose, and this analysis has no way, from the already-
            // evaluated value alone, to tell those cases apart from a
            // plain `{name: value}`. Telling them apart needs a
            // key-completeness flag threaded through every place a
            // `Kind::Object` is built, which is a bigger change than this
            // fixed it; staying conservative here is the safe default
            // until that exists.
            "Object" | "Array" | "Buffer" | "Promise" | "String" => {
                return self.carried(args.all_taint(), node, frame, "copied");
            }
            _ => {}
        }

        self.database_sinks(node, object_text, receiver, method, args, frame);

        // Callbacks run with what the receiver holds.
        let element = Val::tainted(receiver.taint.clone());
        let mut returned = None;
        for value in &args.values {
            if matches!(value.kind, Kind::Func(..)) {
                let given: Vec<Val<'t>> = match method {
                    "then" | "map" | "forEach" | "filter" | "find" | "some" | "every"
                    | "flatMap" => vec![element.clone()],
                    "reduce" => vec![Val::default(), element.clone()],
                    _ => Vec::new(),
                };
                returned = join(returned, self.callback(value, env, &given, frame).taint);
            }
        }

        match method {
            "replace" | "replaceAll" => {
                let mut value = stringified(receiver.clone());
                let replacement = args.get(1);
                if let Kind::Regex(pattern) = &args.get(0).kind {
                    value = value.clear(replacement_cleans(pattern, replacement.text()));
                }
                let taint = join(value.taint, join(replacement.taint, returned));
                self.carried(taint, node, frame, "rewritten by replace()")
            }
            "toString" | "valueOf" | "slice" | "substring" | "substr" | "trim" | "trimStart"
            | "trimEnd" | "toLowerCase" | "toUpperCase" | "split" | "padStart" | "padEnd"
            | "repeat" | "normalize" | "at" | "charAt" => stringified(receiver.clone()),
            "concat" | "join" | "reverse" | "sort" | "flat" | "pop" | "shift" => {
                let taint = join(receiver.taint.clone(), args.all_taint());
                self.carried(taint, node, frame, "combined")
            }
            "map" | "flatMap" => self.carried(returned, node, frame, "mapped"),
            "filter" | "find" => Val::tainted(receiver.taint.clone()),
            "then" | "catch" | "finally" => Val::tainted(returned),
            "push" | "unshift" | "set" | "add" | "append" => {
                // The collection now holds what was put in it.
                if object.kind() == "identifier"
                    && let Some(taint) = args.all_taint()
                {
                    let holder = env.entry(object_text.to_owned()).or_default();
                    holder.taint = join(holder.taint.take(), Some(taint));
                }
                Val::default()
            }
            _ => Val::default(),
        }
    }

    fn database_sinks(
        &mut self,
        node: Node<'t>,
        object_text: &str,
        receiver: &Val<'t>,
        method: &str,
        args: &Args<'t>,
        frame: &Frame<'t>,
    ) {
        let first = args.get(0);
        let db_like = DB_LIKE.is_match(object_text);
        let sql_text = SQL_TEXT.is_match(first.text());
        let sql = match method {
            "query" | "prepare" | "execute" => db_like || sql_text,
            "exec" => db_like && !matches!(receiver.kind, Kind::Regex(_)),
            "all" | "get" | "run" | "each" | "raw" => db_like && sql_text,
            "$queryRawUnsafe" | "$executeRawUnsafe" => true,
            _ => false,
        };
        if sql && !matches!(first.kind, Kind::Object(_) | Kind::Func(..) | Kind::Array) {
            self.sink(class::SQL, "a SQL statement", &first, node, frame);
        }
        let where_exempt = has_where_key(&first) && !self.prisma_files.contains(&frame.file);
        if NOSQL_METHODS.contains(&method)
            && !matches!(receiver.kind, Kind::Array | Kind::Literal(_))
            && !matches!(first.kind, Kind::Func(..) | Kind::Literal(_) | Kind::Array)
            && !where_exempt
            && !self.sql_orm_files.contains(&frame.file)
        {
            self.sink(class::NOSQL, "a database query object", &first, node, frame);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn response_call(
        &mut self,
        node: Node<'t>,
        object: Node<'t>,
        method: &str,
        safe_type: bool,
        args: &Args<'t>,
        env: &mut Env<'t>,
        frame: &mut Frame<'t>,
    ) -> Val<'t> {
        let file = self.file(frame.file);
        let same = |safe| Val::of(Kind::Response { safe_type: safe });
        // A content type set in a statement of its own lasts for the response.
        let set_safe = |safe: bool, env: &mut Env<'t>| {
            let root = file
                .text(object)
                .split(['.', '('])
                .next()
                .unwrap_or_default();
            env.insert(root.to_owned(), same(safe));
        };
        match method {
            "type" | "contentType" => {
                let kind = args.get(0).text().to_ascii_lowercase();
                let safe = !kind.is_empty()
                    && !kind.contains("html")
                    && !kind.contains("svg")
                    && !kind.contains("xml");
                set_safe(safe, env);
                return same(safe);
            }
            "set" | "setHeader" | "header" | "append" => {
                let name = args.get(0);
                let value = args.get(1);
                let header = name.text().to_ascii_lowercase();
                self.sink(class::HEADER, "a response header name", &name, node, frame);
                if header == "content-type" {
                    let kind = value.text().to_ascii_lowercase();
                    let safe = !kind.is_empty() && !kind.contains("html");
                    set_safe(safe, env);
                    return same(safe);
                }
                if header == "location" {
                    self.sink(class::REDIRECT, "a redirect target", &value, node, frame);
                }
                if header == "set-cookie" {
                    self.sink(class::HEADER, "a Set-Cookie header", &value, node, frame);
                }
            }
            "writeHead" => {
                let headers = args.values.iter().find_map(|v| match &v.kind {
                    Kind::Object(map) => Some(map.clone()),
                    _ => None,
                });
                for (name, value) in headers.iter().flat_map(|m| m.iter()) {
                    if name.eq_ignore_ascii_case("location") {
                        self.sink(class::REDIRECT, "a redirect target", value, node, frame);
                    }
                    if name.eq_ignore_ascii_case("content-type") {
                        set_safe(!value.text().contains("html"), env);
                    }
                }
            }
            "cookie" => {
                self.sink(class::HEADER, "a cookie name", &args.get(0), node, frame);
            }
            "send" | "end" | "write" => {
                let body = args.get(0);
                // Objects are sent as JSON; only text is rendered as a page.
                let object_like = matches!(body.kind, Kind::Object(_) | Kind::Array)
                    || body.taint.as_ref().is_some_and(|t| t.container);
                if !safe_type && !object_like {
                    self.sink(class::HTML, "an HTML response", &body, node, frame);
                }
            }
            "redirect" | "location" => {
                let url = args.values.last().cloned().unwrap_or_default();
                self.sink(class::REDIRECT, "a redirect target", &url, node, frame);
            }
            "sendFile" | "download" | "sendfile" => {
                let rooted = args
                    .values
                    .iter()
                    .skip(1)
                    .any(|v| matches!(&v.kind, Kind::Object(map) if map.contains_key("root")));
                if !rooted {
                    self.sink(
                        class::PATH,
                        "a file path to send",
                        &args.get(0),
                        node,
                        frame,
                    );
                }
            }
            "render" => {
                self.sink(class::PATH, "a template name", &args.get(0), node, frame);
            }
            _ => {}
        }
        same(safe_type)
    }

    fn package_call(
        &mut self,
        node: Node<'t>,
        package: &str,
        member: &str,
        args: &Args<'t>,
        env: &mut Env<'t>,
        frame: &mut Frame<'t>,
    ) -> Val<'t> {
        let package = package.strip_prefix("node:").unwrap_or(package);
        let last = member.rsplit('.').next().unwrap_or(member);
        let first = args.get(0);
        let mut callbacks: Vec<Val<'t>> = args
            .values
            .iter()
            .filter(|v| matches!(v.kind, Kind::Func(..)))
            .cloned()
            .collect();
        let result = match package {
            "child_process" => {
                self.shell(node, last, args, frame);
                Val::default()
            }
            "fs" | "fs/promises" | "fs-extra" => {
                if FS_METHODS.contains(&last) {
                    self.sink(class::PATH, "a file system path", &first, node, frame);
                    if matches!(last, "rename" | "copyFile") {
                        self.sink(class::PATH, "a file system path", &args.get(1), node, frame);
                    }
                }
                Val::default()
            }
            "path" | "path/posix" | "path/win32" => {
                let mut value = self.carried(args.all_taint(), node, frame, "built into a path");
                if let Some(t) = &mut value.taint {
                    t.resolved |= matches!(last, "join" | "resolve" | "normalize");
                    t.text.clear();
                }
                match last {
                    "basename" | "extname" => value.clear(class::PATH),
                    _ => value,
                }
            }
            "vm" => {
                if last.starts_with("run") || matches!(last, "compileFunction" | "Script") {
                    self.sink(class::CODE, "code that is executed", &first, node, frame);
                }
                Val::default()
            }
            "http" | "https" if matches!(last, "get" | "request") => {
                self.outgoing(node, &first, frame);
                Val::default()
            }
            "axios" | "got" | "node-fetch" | "needle" | "request" | "superagent" | "undici"
            | "ky" => {
                if matches!(
                    last,
                    "" | "get"
                        | "post"
                        | "put"
                        | "patch"
                        | "delete"
                        | "head"
                        | "request"
                        | "fetch"
                        | "default"
                ) {
                    self.outgoing(node, &first, frame);
                }
                Val::default()
            }
            "escape-html"
            | "he"
            | "xss"
            | "dompurify"
            | "isomorphic-dompurify"
            | "sanitize-html" => self
                .carried(args.all_taint(), node, frame, "escaped for HTML")
                .clear(class::HTML),
            "validator" => {
                let cleaned = if last.starts_with("escape") {
                    class::HTML
                } else {
                    0
                };
                if last.starts_with("is") {
                    Val::default()
                } else {
                    self.carried(first.taint.clone(), node, frame, "passed through validator")
                        .clear(cleaned)
                }
            }
            "shell-quote" | "shell-escape" | "shescape" => self
                .carried(args.all_taint(), node, frame, "quoted for the shell")
                .clear(class::SHELL),
            "sqlstring" | "pg-format" => self
                .carried(args.all_taint(), node, frame, "escaped for SQL")
                .clear(class::SQL),
            "util" if last == "promisify" => first.clone(),
            "util" | "url" | "querystring" | "lodash" | "deepmerge" | "merge" => {
                self.carried(args.all_taint(), node, frame, "passed through a helper")
            }
            _ => Val::default(),
        };
        for callback in callbacks.drain(..) {
            self.callback(&callback, env, &[], frame);
        }
        result
    }

    fn outgoing(&mut self, node: Node<'t>, target: &Val<'t>, frame: &Frame<'t>) {
        let target = match &target.kind {
            Kind::Object(map) => map
                .get("url")
                .or_else(|| map.get("uri"))
                .or_else(|| map.get("hostname"))
                .or_else(|| map.get("host"))
                .cloned()
                .unwrap_or_default(),
            _ => target.clone(),
        };
        self.sink(class::SSRF, "an outgoing request", &target, node, frame);
    }

    fn shell(&mut self, node: Node<'t>, method: &str, args: &Args<'t>, frame: &Frame<'t>) {
        let first = args.get(0);
        match method {
            "exec" | "execSync" => {
                if first.taint.is_none()
                    && args
                        .nodes
                        .first()
                        .is_some_and(|n| !matches!(n.kind(), "string"))
                    && !matches!(first.kind, Kind::Literal(_))
                {
                    self.dangerous("shell command built at run time", node, frame);
                }
                self.sink(class::SHELL, "a shell command", &first, node, frame);
            }
            "spawn" | "spawnSync" | "execFile" | "execFileSync" | "fork" => {
                self.sink(class::SHELL, "the program to run", &first, node, frame);
                let shell = args
                    .values
                    .iter()
                    .any(|v| matches!(&v.kind, Kind::Object(map) if map.contains_key("shell")));
                let interpreter = matches!(
                    first.text().rsplit('/').next().unwrap_or_default(),
                    "sh" | "bash" | "zsh" | "cmd" | "cmd.exe" | "powershell" | "pwsh"
                );
                if shell || interpreter {
                    let list = args.get(1);
                    self.sink(class::SHELL, "a shell command", &list, node, frame);
                }
            }
            _ => {}
        }
    }

    fn global_call(
        &mut self,
        node: Node<'t>,
        name: &str,
        args: &Args<'t>,
        env: &mut Env<'t>,
        frame: &mut Frame<'t>,
    ) -> Val<'t> {
        let first = args.get(0);
        let computed = args
            .nodes
            .first()
            .is_some_and(|n| n.kind() != "string" && !matches!(first.kind, Kind::Literal(_)));
        for value in &args.values {
            if matches!(value.kind, Kind::Func(..)) {
                self.callback(value, env, &[], frame);
            }
        }
        match name {
            "require" | "import" => {
                if let Some(spec) = args
                    .nodes
                    .first()
                    .and_then(|n| string_value(self.file(frame.file), *n))
                {
                    return match self.import(frame.file, &spec) {
                        Some(Module::File(index)) => self.exports_of(index),
                        Some(module) => Val::of(Kind::Module(module)),
                        None => Val::default(),
                    };
                }
                self.sink(
                    class::REQUIRE,
                    "a module path that is loaded",
                    &first,
                    node,
                    frame,
                );
                Val::default()
            }
            "eval" => {
                if computed {
                    self.dangerous("eval", node, frame);
                }
                self.sink(class::CODE, "eval", &first, node, frame);
                Val::default()
            }
            "Function" => {
                self.function_constructor(node, args, frame);
                Val::default()
            }
            "setTimeout" | "setInterval" => {
                if !matches!(first.kind, Kind::Func(..)) {
                    self.sink(
                        class::CODE,
                        "a timer that runs a string",
                        &first,
                        node,
                        frame,
                    );
                }
                Val::default()
            }
            "fetch" => {
                self.outgoing(node, &first, frame);
                Val::default()
            }
            "RegExp" => {
                self.sink(class::REGEX, "a regular expression", &first, node, frame);
                Val::default()
            }
            "parseInt" | "parseFloat" | "Number" | "Boolean" | "BigInt" | "isNaN" => Val::default(),
            "String" => stringified(first),
            "encodeURIComponent" => self
                .carried(first.taint, node, frame, "URL-encoded")
                .clear(class::HTML | class::REDIRECT | class::SSRF | class::PATH | class::HEADER),
            "encodeURI" => self
                .carried(first.taint, node, frame, "URL-encoded")
                .clear(class::HTML | class::HEADER),
            "decodeURIComponent" | "decodeURI" | "atob" | "unescape" => {
                self.carried(first.taint, node, frame, "decoded")
            }
            _ if HTML_ESCAPER.is_match(name) => self
                .carried(first.taint, node, frame, "escaped for HTML")
                .clear(class::HTML),
            _ => Val::default(),
        }
    }

    fn function_constructor(&mut self, node: Node<'t>, args: &Args<'t>, frame: &Frame<'t>) {
        let computed = args
            .nodes
            .iter()
            .zip(&args.values)
            .any(|(n, v)| n.kind() != "string" && !matches!(v.kind, Kind::Literal(_)));
        if computed {
            self.dangerous("Function constructor", node, frame);
        }
        let body = Val::tainted(args.all_taint());
        self.sink(class::CODE, "the Function constructor", &body, node, frame);
    }

    pub fn construct(
        &mut self,
        node: Node<'t>,
        env: &mut Env<'t>,
        frame: &mut Frame<'t>,
    ) -> Val<'t> {
        let file = self.file(frame.file);
        let Some(constructor) = node.child_by_field_name("constructor") else {
            return Val::default();
        };
        let nodes: Vec<Node<'t>> = node
            .child_by_field_name("arguments")
            .map(|a| {
                a.named_children(&mut a.walk())
                    .filter(|c| c.kind() != "comment")
                    .collect()
            })
            .unwrap_or_default();
        let values: Vec<Val<'t>> = nodes.iter().map(|n| self.eval(*n, env, frame)).collect();
        let args = Args { nodes, values };
        let target = self.eval(constructor, env, frame);
        let name = file.text(constructor);
        match (&target.kind, name) {
            (Kind::Object(_), _) => target,
            (Kind::Member(package, member), _) => {
                let (package, member) = (package.clone(), member.clone());
                self.package_call(node, &package, &member, &args, env, frame)
            }
            (_, "Function") => {
                self.function_constructor(node, &args, frame);
                Val::default()
            }
            (_, "RegExp") => {
                self.sink(
                    class::REGEX,
                    "a regular expression",
                    &args.get(0),
                    node,
                    frame,
                );
                Val::default()
            }
            (_, "URL") => {
                let taint = args.all_taint();
                let mut url = self.carried(taint, node, frame, "parsed as a URL");
                if let Some(t) = &mut url.taint {
                    t.text.clear();
                }
                url
            }
            (_, "Set" | "Map" | "Array") => Val {
                taint: args.all_taint(),
                kind: Kind::Array,
            },
            _ => Val::default(),
        }
    }

    /// Applies what is known when `condition` turned out to be `truth`.
    pub fn assume(
        &mut self,
        condition: Node<'t>,
        truth: bool,
        env: &mut Env<'t>,
        frame: &mut Frame<'t>,
    ) {
        let facts = self.facts(condition, truth, env, frame);
        let file = self.file(frame.file);
        let mut changes: Vec<(Node<'t>, u16)> = Vec::new();
        for fact in &facts {
            match fact {
                Fact::Clean(node, bits) => changes.push((*node, *bits)),
                // A path on this site. For browsers `/\host` is `//host`, another site.
                Fact::StartsWithSlash(n) => {
                    let same = |m: &Node<'t>| file.text(*m) == file.text(*n);
                    if facts
                        .iter()
                        .any(|f| matches!(f, Fact::NotProtocolRelative(m) if same(m)))
                    {
                        changes.push((*n, class::SSRF));
                        if facts
                            .iter()
                            .any(|f| matches!(f, Fact::NoBackslash(m) if same(m)))
                        {
                            changes.push((*n, class::REDIRECT));
                        }
                    }
                }
                Fact::NotProtocolRelative(_) | Fact::NoBackslash(_) => {}
            }
        }
        for (node, bits) in changes {
            let key = self.file(frame.file).text(node).to_owned();
            let value = match env.get(&key) {
                Some(v) => v.clone(),
                None => self.eval(node, env, frame),
            };
            env.insert(key, value.clear(bits));
        }
    }

    fn facts(
        &mut self,
        condition: Node<'t>,
        truth: bool,
        env: &mut Env<'t>,
        frame: &mut Frame<'t>,
    ) -> Vec<Fact<'t>> {
        self.syntax_depth += 1;
        self.steps += 1;
        let result = if self.over_budget(frame.file) {
            Vec::new()
        } else {
            self.facts_inner(condition, truth, env, frame)
        };
        self.syntax_depth -= 1;
        result
    }

    fn facts_inner(
        &mut self,
        condition: Node<'t>,
        truth: bool,
        env: &mut Env<'t>,
        frame: &mut Frame<'t>,
    ) -> Vec<Fact<'t>> {
        let file = self.file(frame.file);
        match condition.kind() {
            "parenthesized_expression" => first_named(condition)
                .map(|c| self.facts(c, truth, env, frame))
                .unwrap_or_default(),
            "unary_expression" => {
                let negates = condition
                    .child_by_field_name("operator")
                    .is_some_and(|o| file.text(o) == "!");
                match condition.child_by_field_name("argument") {
                    Some(argument) if negates => self.facts(argument, !truth, env, frame),
                    _ => Vec::new(),
                }
            }
            "binary_expression" => self.binary_facts(condition, truth, env, frame),
            "call_expression" => self.call_facts(condition, truth, env, frame),
            "identifier" => stored_check(file, condition)
                .map(|check| self.facts(check, truth, env, frame))
                .unwrap_or_default(),
            _ => Vec::new(),
        }
    }

    fn binary_facts(
        &mut self,
        condition: Node<'t>,
        truth: bool,
        env: &mut Env<'t>,
        frame: &mut Frame<'t>,
    ) -> Vec<Fact<'t>> {
        let file = self.file(frame.file);
        let (Some(left), Some(operator), Some(right)) = (
            condition.child_by_field_name("left"),
            condition.child_by_field_name("operator"),
            condition.child_by_field_name("right"),
        ) else {
            return Vec::new();
        };
        let operator = file.text(operator);
        match (operator, truth) {
            // Both sides hold.
            ("&&", true) | ("||", false) => {
                let mut facts = self.facts(left, truth, env, frame);
                facts.extend(self.facts(right, truth, env, frame));
                facts
            }
            // One side holds, not known which: only what both promise.
            ("&&", false) | ("||", true) => {
                let a = self.facts(left, truth, env, frame);
                let b = self.facts(right, truth, env, frame);
                a.into_iter()
                    .filter(|x| b.iter().any(|y| x.same(y, |n| file.text(n))))
                    .collect()
            }
            ("===" | "==", holds) | ("!==" | "!=", holds) => {
                let equal = operator.starts_with('=') == holds;
                if left.kind() == "unary_expression" && file.text(left).starts_with("typeof") {
                    let Some(subject) = left.child_by_field_name("argument") else {
                        return Vec::new();
                    };
                    let kind = string_value(file, right).unwrap_or_default();
                    return match (equal, kind.as_str()) {
                        (true, "string") => vec![Fact::Clean(subject, class::NOSQL)],
                        (true, "number" | "boolean") => vec![Fact::Clean(subject, class::ALL)],
                        _ => Vec::new(),
                    };
                }
                let constant = |n: Node<'t>| {
                    matches!(n.kind(), "string" | "number" | "true" | "false" | "null")
                };
                match (constant(left), constant(right)) {
                    (false, true) if equal => vec![host_fact(left, file, class::ALL)],
                    (true, false) if equal => vec![host_fact(right, file, class::ALL)],
                    _ => Vec::new(),
                }
            }
            ("in", true) => vec![Fact::Clean(left, class::ALL)],
            _ => Vec::new(),
        }
    }

    fn call_facts(
        &mut self,
        call: Node<'t>,
        truth: bool,
        env: &mut Env<'t>,
        frame: &mut Frame<'t>,
    ) -> Vec<Fact<'t>> {
        let file = self.file(frame.file);
        let (Some(callee), Some(arguments)) = (
            call.child_by_field_name("function"),
            call.child_by_field_name("arguments"),
        ) else {
            return Vec::new();
        };
        let args: Vec<Node<'t>> = arguments.named_children(&mut arguments.walk()).collect();
        let Some(&first) = args.first() else {
            return Vec::new();
        };
        let object = callee.child_by_field_name("object");
        let method = callee
            .child_by_field_name("property")
            .map(|p| file.text(p))
            .unwrap_or_default();
        match (object, method) {
            (Some(object), "test") if truth => match self.eval(object, env, frame).kind {
                Kind::Regex(pattern) if anchored(&pattern) => vec![Fact::Clean(first, class::ALL)],
                _ => Vec::new(),
            },
            (Some(subject), "match") if truth => match self.eval(first, env, frame).kind {
                Kind::Regex(pattern) if anchored(&pattern) => {
                    vec![Fact::Clean(subject, class::ALL)]
                }
                _ => Vec::new(),
            },
            (Some(subject), "startsWith") => {
                let prefix = self.eval(first, env, frame);
                let resolved = self
                    .eval(subject, env, frame)
                    .taint
                    .is_some_and(|t| t.resolved);
                match (prefix.text(), truth) {
                    ("/", true) => vec![Fact::StartsWithSlash(subject)],
                    ("//", false) => vec![Fact::NotProtocolRelative(subject)],
                    // As written in the source: one backslash is two characters.
                    (r"/\\", false) => vec![Fact::NoBackslash(subject)],
                    // A resolved path that stays under a fixed base.
                    _ if truth && resolved => vec![Fact::Clean(subject, class::PATH)],
                    (text, true) if text.contains("://") && text.matches('/').count() >= 3 => {
                        vec![Fact::Clean(subject, class::REDIRECT | class::SSRF)]
                    }
                    _ => Vec::new(),
                }
            }
            (Some(subject), "includes")
                // Without a separator a name cannot lead out of its folder.
                if !truth && matches!(self.eval(first, env, frame).text(), ".." | "/") =>
            {
                vec![Fact::Clean(subject, class::PATH)]
            }
            (Some(subject), "includes")
                if !truth && self.eval(first, env, frame).text() == r"\\" =>
            {
                vec![Fact::NoBackslash(subject)]
            }
            // `ALLOWED.includes(x)`, `allowed.has(x)`: an allow-list.
            (Some(list), "includes" | "has" | "hasOwnProperty")
                if truth && self.eval(list, env, frame).taint.is_none() =>
            {
                vec![host_fact(first, file, class::ALL)]
            }
            (Some(object), "hasOwn") if truth && file.text(object) == "Object" => args
                .get(1)
                .map(|key| vec![Fact::Clean(*key, class::ALL)])
                .unwrap_or_default(),
            (Some(object), "isInteger" | "isFinite" | "isSafeInteger")
                if truth && file.text(object) == "Number" =>
            {
                vec![Fact::Clean(first, class::ALL)]
            }
            _ => {
                // A project helper that checks an allow-list.
                let Kind::Func(f, function) = self.eval(callee, env, frame).kind else {
                    return Vec::new();
                };
                let source = self.file(f);
                match validates(source, function) {
                    0 => Vec::new(),
                    _ if !truth => Vec::new(),
                    bits => vec![Fact::Clean(first, bits)],
                }
            }
        }
    }
}

/// The expression behind `const ok = ...` for a condition `ok` in the same function, as long as
/// nothing it looked at was given another value in between.
fn stored_check<'t>(file: &pc_js::SourceFile, name: Node<'t>) -> Option<Node<'t>> {
    let mut at = name;
    let check = loop {
        let parent = at.parent()?;
        if is_function(parent) {
            return None;
        }
        let declared = parent
            .named_children(&mut parent.walk())
            .take_while(|n| n.end_byte() <= at.start_byte())
            .filter(|n| matches!(n.kind(), "lexical_declaration" | "variable_declaration"))
            .flat_map(|n| n.named_children(&mut n.walk()).collect::<Vec<_>>())
            .find(|d| {
                d.child_by_field_name("name")
                    .is_some_and(|n| file.text(n) == file.text(name))
            });
        if let Some(declared) = declared {
            let constant = declared.parent()?.child_by_field_name("kind")?;
            if file.text(constant) != "const" {
                return None;
            }
            break declared.child_by_field_name("value")?;
        }
        at = parent;
    };
    let mut read = Vec::new();
    pc_js::walk(check, &mut |n| {
        if n.kind() == "identifier" {
            read.push(file.text(n));
        }
    });
    let mut changed = false;
    pc_js::walk(at.parent()?, &mut |n| {
        let target = match n.kind() {
            "assignment_expression" | "augmented_assignment_expression" => "left",
            "update_expression" => "argument",
            "variable_declarator" => "name",
            _ => return,
        };
        if n.start_byte() < check.end_byte() || n.start_byte() >= name.start_byte() {
            return;
        }
        if let Some(target) = n.child_by_field_name(target) {
            pc_js::walk(target, &mut |part| {
                changed |= matches!(
                    part.kind(),
                    "identifier" | "shorthand_property_identifier_pattern"
                ) && read.contains(&file.text(part));
            });
        }
    });
    (!changed).then_some(check)
}

/// What a function vouches for if its body looks like an allow-list check.
fn validates(file: &pc_js::SourceFile, function: Node<'_>) -> u16 {
    static PATTERN: LazyLock<Regex> = LazyLock::new(|| rx(r"/\^[^/\n]+\$/[a-z]*\.test\("));
    let body = file.text(function);
    if PATTERN.is_match(body) {
        return class::ALL;
    }
    let parameters: Vec<&str> = super::taint::parameters(function)
        .into_iter()
        .map(|p| file.text(p))
        .collect();
    let mut bits = 0;
    pc_js::walk(function, &mut |node| {
        let method = node.child_by_field_name("property").map(|p| file.text(p));
        if node.kind() != "member_expression" || !matches!(method, Some("includes" | "has")) {
            return;
        }
        let mut subject = node;
        while let Some(inner) = subject
            .child_by_field_name("object")
            .or_else(|| subject.child_by_field_name("function"))
        {
            subject = inner;
        }
        // `url.includes('https://ours')` also holds for `https://theirs/?https://ours`.
        bits |= if parameters.contains(&file.text(subject)) && !body.contains(".startsWith(") {
            class::ALL & !(class::REDIRECT | class::SSRF)
        } else {
            class::ALL
        };
    });
    bits
}

/// Checking `url.hostname` against a list vouches for where `url` points.
fn host_fact<'t>(node: Node<'t>, file: &pc_js::SourceFile, bits: u16) -> Fact<'t> {
    let is_host = node.kind() == "member_expression"
        && node
            .child_by_field_name("property")
            .is_some_and(|p| matches!(file.text(p), "host" | "hostname" | "origin"));
    match node.child_by_field_name("object") {
        Some(object) if is_host && !is_function(object) => {
            Fact::Clean(object, class::SSRF | class::REDIRECT)
        }
        _ => Fact::Clean(node, bits),
    }
}

enum Fact<'t> {
    Clean(Node<'t>, u16),
    StartsWithSlash(Node<'t>),
    NotProtocolRelative(Node<'t>),
    NoBackslash(Node<'t>),
}

impl<'t> Fact<'t> {
    fn same(&self, other: &Self, text: impl Fn(Node<'t>) -> &'t str) -> bool {
        match (self, other) {
            (Fact::Clean(a, x), Fact::Clean(b, y)) => x == y && text(*a) == text(*b),
            (Fact::StartsWithSlash(a), Fact::StartsWithSlash(b))
            | (Fact::NotProtocolRelative(a), Fact::NotProtocolRelative(b))
            | (Fact::NoBackslash(a), Fact::NoBackslash(b)) => text(*a) == text(*b),
            _ => false,
        }
    }
}
