//! Which request inputs a handler reads.

use crate::interp::{
    Func, Interp, MAX_NAME, Value, field, is_function_kind, named, param_patterns, unwrap_expr,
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

/// Adds what `func` reads from the request. `budget` is the number of syntax nodes
/// that may still be read, shared by every handler.
pub(crate) fn collect<'a>(
    interp: &Interp<'a>,
    func: Func<'a>,
    out: &mut Vec<Param>,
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
        out,
        budget,
        follow: FOLLOW,
    };
    scan.bind(*first, &Alias::Request);
    scan.body();
}

fn location_of(property: &str) -> Option<ParamLocation> {
    match property {
        "query" => Some(ParamLocation::Query),
        "body" => Some(ParamLocation::Body),
        "headers" => Some(ParamLocation::Header),
        "cookies" | "signedCookies" => Some(ParamLocation::Cookie),
        "params" => Some(ParamLocation::Path),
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
    out: &'o mut Vec<Param>,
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

    fn add(&mut self, location: ParamLocation, name: &str, node: Node<'_>) {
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
        });
    }

    fn body(&mut self) {
        let Some(body) = field(self.func.node, "body") else {
            return;
        };
        if *self.budget == 0 {
            return;
        }
        let mut nodes = Vec::new();
        pc_js::walk(body, &mut |n| nodes.push(n));
        *self.budget = self.budget.saturating_sub(nodes.len());
        for node in nodes {
            match node.kind() {
                "variable_declarator" => {
                    if let (Some(pattern), Some(value)) =
                        (field(node, "name"), field(node, "value"))
                        && let Some(alias) = self.resolve(value)
                    {
                        self.bind(pattern, &alias);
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
                "member_expression" | "subscript_expression" => self.access(node),
                "call_expression" => self.call(node),
                _ => {}
            }
        }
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
            // `req.body || {}`
            "binary_expression" => self.resolve_within(field(node, "left")?, depth),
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
        let Some(parent) = node.parent() else {
            return;
        };
        // An inner link of a longer chain is handled with the chain.
        if matches!(parent.kind(), "member_expression" | "subscript_expression")
            && field(parent, "object") == Some(node)
            && self.key(parent).is_some_and(|k| !is_builtin_member(&k))
            && !is_callee(parent)
        {
            return;
        }
        let mut target = node;
        // `req.body.name.trim()` reads `name`; `.length` is not an input.
        while let Some(object) = field(target, "object") {
            let builtin = self.key(target).is_some_and(|k| is_builtin_member(&k));
            if is_callee(target) || builtin {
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
        if self.follow == 0 {
            return;
        }
        let passed: Vec<(usize, Alias)> = args
            .iter()
            .enumerate()
            .filter_map(|(i, a)| Some((i, self.resolve(*a)?)))
            .collect();
        if passed.is_empty() {
            return;
        }
        let Some(target) = self.callee(callee) else {
            return;
        };
        if target.node.id() == self.func.node.id() || !is_function_kind(target.node.kind()) {
            return;
        }
        let patterns = param_patterns(target.node);
        let mut scan = Scan {
            interp: self.interp,
            func: target,
            aliases: HashMap::new(),
            out: self.out,
            budget: self.budget,
            follow: self.follow - 1,
        };
        for (i, alias) in &passed {
            if let Some(pattern) = patterns.get(*i) {
                scan.bind(*pattern, alias);
            }
        }
        scan.body();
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

fn is_callee(node: Node<'_>) -> bool {
    node.parent()
        .is_some_and(|p| p.kind() == "call_expression" && field(p, "function") == Some(node))
}

fn is_builtin_member(name: &str) -> bool {
    matches!(name, "length" | "toString" | "constructor" | "prototype")
}
