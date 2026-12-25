//! The inputs of one endpoint, read from the signatures of its handler and dependencies and
//! from what they ask a `Request` for.

use super::calls::parameter_name;
use super::depends::Depended;
use super::interp::{Ctx, Def, Interp, Val, Written};
use super::syntax::{Args, children, field, last_name, string_value, unwrapped, walk};
use super::types::{Field, Kind};
use super::values::{Example, examples};
use pc_core::ParamLocation;
use std::collections::{HashMap, HashSet};
use tree_sitter::Node;

const MAX_INPUTS: usize = 200;
const MAX_MODEL_DEPTH: usize = 4;
/// Models read into for one endpoint: models that hold each other many times over multiply.
const MAX_MODELS: usize = 500;
const MARKERS: [&str; 7] = ["Query", "Path", "Body", "Form", "File", "Header", "Cookie"];

pub(crate) struct Input {
    pub name: String,
    pub location: ParamLocation,
    pub file: usize,
    pub line: u32,
    pub examples: Vec<Example>,
}

/// What reading the functions of one endpoint gave.
#[derive(Default)]
pub(crate) struct Read<'a> {
    inputs: Vec<Input>,
    /// Body parameters, whose names depend on how many there are.
    bodies: Vec<Body<'a>>,
    /// Every function that runs for the endpoint and was read.
    pub functions: Vec<Def<'a>>,
    /// Whether it refuses some callers, or something in front of it was not read.
    pub closed: bool,
    pub form: bool,
    pub email: bool,
    /// The handler, and the names of the dependencies its own parameters ask for.
    pub handler: Option<(usize, usize)>,
    pub asked_for: Vec<String>,
    seen: HashSet<(usize, usize)>,
    /// How many models have been read into, and whether some were left unread.
    models: usize,
    pub cut: bool,
}

struct Body<'a> {
    name: String,
    kind: Kind<'a>,
    embed: bool,
    file: usize,
    line: u32,
    default: Option<(Node<'a>, usize)>,
    calls: Vec<Written<'a>>,
}

/// One parameter of a signature, with what was written about it.
struct Parameter<'a> {
    name: &'a str,
    line: u32,
    annotation: Option<Node<'a>>,
    default: Option<Node<'a>>,
}

fn parameters<'a>(interp: &Interp<'a>, def: Def<'a>) -> Vec<Parameter<'a>> {
    let Some(list) = field(def.node, "parameters") else {
        return Vec::new();
    };
    children(list)
        .into_iter()
        .filter_map(|p| {
            let name = interp.text(def.file, parameter_name(p)?);
            Some(Parameter {
                name,
                line: p.start_position().row as u32 + 1,
                annotation: field(p, "type"),
                default: field(p, "value"),
            })
        })
        .collect()
}

impl<'a> Interp<'a> {
    /// The function of FastAPI or Pydantic a call is made to, such as `Query` or `Depends`.
    pub fn marker_of(&mut self, call: &Written<'a>) -> Option<&'static str> {
        if call.node.kind() != "call" {
            return None;
        }
        let function = field(call.node, "function")?;
        let written = last_name(&self.files[call.file], function);
        let mut ctx = self.context_of(call);
        let name = match self.read_value(function, &mut ctx) {
            Val::External(dotted)
                if dotted.starts_with("fastapi") || dotted.starts_with("pydantic") =>
            {
                dotted.rsplit('.').next().unwrap_or_default().to_owned()
            }
            Val::Unknown => written.to_owned(),
            _ => return None,
        };
        MARKERS
            .iter()
            .chain(["Depends", "Security", "Field"].iter())
            .find(|m| **m == name)
            .copied()
    }

    /// Reads a function that runs for the endpoint: its parameters are inputs or lead to
    /// further functions.
    pub fn read_function(
        &mut self,
        def: Def<'a>,
        locals: super::interp::Captured,
        path_names: &[String],
        read: &mut Read<'a>,
    ) {
        if !read.seen.insert((def.file, def.node.id())) || read.functions.len() > 100 {
            return;
        }
        read.functions.push(def);
        let mut requests = Vec::new();
        for parameter in parameters(self, def) {
            if matches!(parameter.name, "self" | "cls") || read.inputs.len() >= MAX_INPUTS {
                continue;
            }
            let mut ctx = Ctx {
                file: def.file,
                locals: self.locals_of(locals),
                returned: None,
            };
            self.parameter(&parameter, def, &mut ctx, path_names, &mut requests, read);
        }
        self.read_requests(def, &requests, read, 0);
    }

    fn parameter(
        &mut self,
        parameter: &Parameter<'a>,
        def: Def<'a>,
        ctx: &mut Ctx<'a>,
        path_names: &[String],
        requests: &mut Vec<&'a str>,
        read: &mut Read<'a>,
    ) {
        let file = def.file;
        let annotation = parameter.annotation.map(|a| self.annotation(a, ctx));
        let (mut kind, mut markers) = match annotation {
            Some(a) => (a.kind, a.markers),
            None => (Kind::Unknown, Vec::new()),
        };
        let mut plain_default = parameter.default;
        // `x: int = Query(1)` and `x = Depends(f)`.
        if let Some(default) = parameter.default {
            let call = match unwrapped(default) {
                node if node.kind() == "call" => Some(self.written(node, ctx)),
                node => match self.read_value(node, ctx) {
                    Val::Written(w) if w.node.kind() == "call" => Some(w),
                    _ => None,
                },
            };
            if let Some(call) = call
                && self.marker_of(&call).is_some()
            {
                markers.push(call);
                plain_default = None;
            }
        }
        let found: Vec<(&'static str, Written<'a>)> = markers
            .iter()
            .filter_map(|m| Some((self.marker_of(m)?, m.clone())))
            .collect();
        if let Some((_, call)) = found
            .iter()
            .find(|(name, _)| matches!(*name, "Depends" | "Security"))
        {
            let target = Args::of(&self.files[call.file], call.node).get(0, "dependency");
            let depended = match target {
                Some(_) => self.depended(call),
                // `Depends()` means the class of the annotation.
                None => match kind {
                    Kind::Model(class) => Depended::Class(class),
                    _ => Depended::Unknown,
                },
            };
            if read.handler == Some((def.file, def.node.id())) {
                let written = self.dependency_name(call).or_else(|| match kind {
                    Kind::Model(class) => {
                        field(class.node, "name").map(|n| self.text(class.file, n).to_owned())
                    }
                    _ => None,
                });
                read.asked_for.extend(written);
            }
            self.read_dependency(depended, path_names, read);
            return;
        }
        match kind {
            Kind::Request => {
                requests.push(parameter.name);
                return;
            }
            Kind::Framework => return,
            _ => {}
        }
        let marker = found.iter().find(|(name, _)| MARKERS.contains(name));
        let calls: Vec<Written<'a>> = found
            .iter()
            .filter(|(name, _)| *name != "Depends")
            .map(|(_, call)| call.clone())
            .collect();
        let alias = calls.iter().find_map(|call| {
            self.string_argument(call, "validation_alias")
                .or_else(|| self.string_argument(call, "alias"))
        });
        let marked = marker.map(|(name, _)| *name);
        if marked == Some("File") && !matches!(kind, Kind::Upload | Kind::List(_)) {
            kind = Kind::Upload;
        }
        let location = match marked {
            Some("Path") => ParamLocation::Path,
            Some("Query") => ParamLocation::Query,
            Some("Header") => ParamLocation::Header,
            Some("Cookie") => ParamLocation::Cookie,
            Some("Body") => ParamLocation::Body,
            Some("Form") => ParamLocation::Body,
            Some("File") => ParamLocation::File,
            _ if path_names.iter().any(|n| n == parameter.name) => ParamLocation::Path,
            _ => match &kind {
                Kind::Upload => ParamLocation::File,
                Kind::List(inner) if matches!(**inner, Kind::Upload) => ParamLocation::File,
                Kind::Model(_) | Kind::Dict | Kind::List(_) => ParamLocation::Body,
                _ => ParamLocation::Query,
            },
        };
        let mut name = alias.clone().unwrap_or_else(|| parameter.name.to_owned());
        if location == ParamLocation::Header && alias.is_none() {
            let keep = calls.iter().any(|c| {
                let args = Args::of(&self.files[c.file], c.node);
                args.named("convert_underscores")
                    .is_some_and(|v| v.kind() == "false")
            });
            if !keep {
                name = name.replace('_', "-");
            }
        }
        let default = plain_default.map(|d| (d, file));
        let form = matches!(marked, Some("Form" | "File")) || location == ParamLocation::File;
        read.form |= form;
        read.email |= matches!(kind, Kind::Scalar(super::types::Scalar::Email));

        if location == ParamLocation::File {
            read.push(name, location, file, parameter.line, Vec::new());
            return;
        }
        if location == ParamLocation::Body && marked != Some("Form") {
            let embed = calls.iter().any(|c| {
                let args = Args::of(&self.files[c.file], c.node);
                args.named("embed").is_some_and(|v| v.kind() == "true")
            });
            read.bodies.push(Body {
                name,
                kind,
                embed,
                file,
                line: parameter.line,
                default,
                calls,
            });
            return;
        }
        // A model of query, header, cookie or form fields: its fields are the inputs.
        if let Kind::Model(class) = kind {
            self.model_inputs(class, "", location, read, 0);
            return;
        }
        let found = examples(self, &kind, default, &calls);
        read.push(name, location, file, parameter.line, found);
    }

    /// Body parameters get their names once all of them are known: a single model is the
    /// whole body, several are each under their own name.
    pub fn finish(&mut self, mut read: Read<'a>) -> (Vec<Input>, Read<'a>) {
        let bodies = std::mem::take(&mut read.bodies);
        let alone = bodies.len() == 1;
        for body in bodies {
            match body.kind {
                Kind::Model(class) => {
                    let prefix = match alone && !body.embed {
                        true => String::new(),
                        false => format!("{}.", body.name),
                    };
                    self.model_inputs(class, &prefix, ParamLocation::Body, &mut read, 0);
                }
                kind => {
                    let found = examples(self, &kind, body.default, &body.calls);
                    read.push(body.name, ParamLocation::Body, body.file, body.line, found);
                }
            }
        }
        (std::mem::take(&mut read.inputs), read)
    }

    fn model_inputs(
        &mut self,
        class: Def<'a>,
        prefix: &str,
        location: ParamLocation,
        read: &mut Read<'a>,
        depth: usize,
    ) {
        read.models += 1;
        if read.models > MAX_MODELS {
            read.cut = true;
            return;
        }
        for field in self.fields(class) {
            if read.inputs.len() >= MAX_INPUTS {
                return;
            }
            self.field_input(field, prefix, location, read, depth);
        }
    }

    fn field_input(
        &mut self,
        field: Field<'a>,
        prefix: &str,
        location: ParamLocation,
        read: &mut Read<'a>,
        depth: usize,
    ) {
        let mut ctx = Ctx::module(field.file);
        let annotation = field.annotation.map(|a| self.annotation(a, &mut ctx));
        let (kind, mut calls) = match annotation {
            Some(a) => (a.kind, a.markers),
            None => (Kind::Unknown, Vec::new()),
        };
        let mut default = field.default.map(|d| (d, field.file));
        if let Some(value) = field.default
            && unwrapped(value).kind() == "call"
        {
            let call = self.written(unwrapped(value), &ctx);
            if self.marker_of(&call) == Some("Field") {
                calls.push(call);
                default = None;
            }
        }
        let alias = calls.iter().find_map(|call| {
            self.string_argument(call, "validation_alias")
                .or_else(|| self.string_argument(call, "alias"))
        });
        let mut name = alias.clone().unwrap_or_else(|| field.name.clone());
        if location == ParamLocation::Header && alias.is_none() {
            name = name.replace('_', "-");
        }
        let name = format!("{prefix}{name}");
        read.email |= matches!(kind, Kind::Scalar(super::types::Scalar::Email));
        match kind {
            // Fields of fields, as long as it is one object and not a list of them.
            Kind::Model(inner) if location == ParamLocation::Body && depth < MAX_MODEL_DEPTH => {
                self.model_inputs(inner, &format!("{name}."), location, read, depth + 1);
            }
            Kind::Upload => read.push(name, ParamLocation::File, field.file, field.line, vec![]),
            kind => {
                let found = examples(self, &kind, default, &calls);
                read.push(name, location, field.file, field.line, found);
            }
        }
    }

    /// What the code asks a `Request` named one of `requests` for.
    fn read_requests(
        &mut self,
        def: Def<'a>,
        requests: &[&'a str],
        read: &mut Read<'a>,
        depth: usize,
    ) {
        if requests.is_empty() {
            return;
        }
        let file = def.file;
        let Some(body) = field(def.node, "body") else {
            return;
        };
        // `data = await request.json()`
        let mut bodies: HashMap<&'a str, bool> = HashMap::new();
        let mut calls = Vec::new();
        walk(body, &mut |node| {
            match node.kind() {
                "assignment" => {
                    if let (Some(left), Some(right)) = (field(node, "left"), field(node, "right"))
                        && left.kind() == "identifier"
                    {
                        calls.push((Some(left), unwrapped(right)));
                    }
                }
                "call" | "subscript" => calls.push((None, node)),
                _ => {}
            }
            true
        });
        for (target, node) in &calls {
            if let Some(target) = target
                && let Some(form) = self.body_of(file, *node, requests)
            {
                bodies.insert(self.text(file, *target), form);
            }
        }
        for (target, node) in calls {
            if target.is_some() {
                continue;
            }
            let line = node.start_position().row as u32 + 1;
            if let Some((object, key)) = self.asked(file, node) {
                let written = self.text(file, object);
                let part = written
                    .split_once('.')
                    .filter(|(r, _)| requests.contains(r))
                    .map(|(_, part)| part);
                let location = match part {
                    Some("query_params") => Some(ParamLocation::Query),
                    Some("headers") => Some(ParamLocation::Header),
                    Some("cookies") => Some(ParamLocation::Cookie),
                    Some("path_params") => Some(ParamLocation::Path),
                    _ => None,
                };
                let location = location.or_else(|| {
                    let from_body = bodies.contains_key(written)
                        || self.body_of(file, object, requests).is_some();
                    from_body.then_some(ParamLocation::Body)
                });
                if let Some(location) = location {
                    let form = bodies.get(written) == Some(&true)
                        || self.body_of(file, object, requests) == Some(true);
                    read.form |= form;
                    read.push(key, location, file, line, Vec::new());
                }
            } else if node.kind() == "call" && depth < 2 {
                self.helper(file, node, requests, read, depth);
            }
        }
    }

    /// A function of the project that is given the request.
    fn helper(
        &mut self,
        file: usize,
        call: Node<'a>,
        requests: &[&'a str],
        read: &mut Read<'a>,
        depth: usize,
    ) {
        let Some(function) = field(call, "function") else {
            return;
        };
        let args = Args::of(&self.files[file], call);
        let given: Vec<usize> = args
            .positional
            .iter()
            .enumerate()
            .filter(|(_, a)| requests.contains(&self.text(file, **a)))
            .map(|(at, _)| at)
            .collect();
        if given.is_empty() {
            return;
        }
        let mut ctx = Ctx::module(file);
        let Val::Func(helper, _) = self.read_value(function, &mut ctx) else {
            return;
        };
        if !read.seen.insert((helper.file, helper.node.id())) {
            return;
        }
        read.functions.push(helper);
        let names: Vec<&'a str> = parameters(self, helper)
            .iter()
            .enumerate()
            .filter(|(at, _)| given.contains(at))
            .map(|(_, p)| p.name)
            .collect();
        self.read_requests(helper, &names, read, depth + 1);
    }

    /// `await request.json()` and `.form()`: whether it is the body, and then whether a form.
    fn body_of(&self, file: usize, node: Node<'a>, requests: &[&str]) -> Option<bool> {
        let node = unwrapped(node);
        if node.kind() != "call" {
            return None;
        }
        let function = self.text(file, field(node, "function")?);
        let (object, method) = function.rsplit_once('.')?;
        let form = match method {
            "json" => false,
            "form" => true,
            _ => return None,
        };
        requests.contains(&object).then_some(form)
    }

    /// `x.get("name")` and `x["name"]`: the object asked and the name.
    fn asked(&self, file: usize, node: Node<'a>) -> Option<(Node<'a>, String)> {
        let (object, key) = match node.kind() {
            "subscript" => (field(node, "value")?, field(node, "subscript")?),
            "call" => {
                let function = field(node, "function")?;
                let method = self.text(file, field(function, "attribute")?);
                if !matches!(method, "get" | "getlist" | "pop") {
                    return None;
                }
                let args = Args::of(&self.files[file], node);
                (field(function, "object")?, *args.positional.first()?)
            }
            _ => return None,
        };
        let key = string_value(&self.files[file], key)?;
        let named = !key.is_empty() && key.len() <= 100;
        named.then_some((unwrapped(object), key))
    }
}

impl<'a> Read<'a> {
    pub fn push(
        &mut self,
        name: String,
        location: ParamLocation,
        file: usize,
        line: u32,
        examples: Vec<Example>,
    ) {
        let same = |i: &Input| {
            i.location == location
                && match location {
                    ParamLocation::Header => i.name.eq_ignore_ascii_case(&name),
                    _ => i.name == name,
                }
        };
        if self.inputs.len() >= MAX_INPUTS || self.inputs.iter().any(same) {
            return;
        }
        self.inputs.push(Input {
            name,
            location,
            file,
            line,
            examples,
        });
    }
}
