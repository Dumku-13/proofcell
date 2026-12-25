//! What a `Depends(...)` stands for: a function or class of the project, a security scheme,
//! or something that cannot be read.

use super::interp::{Ctx, Def, Interp, Locals, Val, Written};
use super::params::Read;
use super::syntax::{Args, children, field, last_name, walk};
use super::types::Kind;
use pc_core::ParamLocation;
use std::rc::Rc;

/// The classes of `fastapi.security`, and what each reads.
const SECURITY: [(&str, ParamLocation, &str); 7] = [
    (
        "OAuth2PasswordBearer",
        ParamLocation::Header,
        "authorization",
    ),
    (
        "OAuth2AuthorizationCodeBearer",
        ParamLocation::Header,
        "authorization",
    ),
    ("OpenIdConnect", ParamLocation::Header, "authorization"),
    ("HTTPBearer", ParamLocation::Header, "authorization"),
    ("HTTPBasic", ParamLocation::Header, "authorization"),
    ("HTTPDigest", ParamLocation::Header, "authorization"),
    ("OAuth2", ParamLocation::Header, "authorization"),
];
const API_KEYS: [(&str, ParamLocation); 3] = [
    ("APIKeyHeader", ParamLocation::Header),
    ("APIKeyQuery", ParamLocation::Query),
    ("APIKeyCookie", ParamLocation::Cookie),
];

pub(crate) enum Depended<'a> {
    Function(Def<'a>, Rc<Locals<'a>>),
    /// Its `__init__` takes the inputs.
    Class(Def<'a>),
    /// An instance of a class of the project that is called: `RoleChecker(["admin"])`.
    Callable(Def<'a>),
    /// A security scheme: the input it reads.
    Scheme(ParamLocation, String, usize, u32),
    /// Not readable, with the name it is written as.
    Unknown,
}

impl<'a> Interp<'a> {
    /// The name shown for a dependency, as it is written.
    pub fn dependency_name(&self, call: &Written<'a>) -> Option<String> {
        let target = Args::of(&self.files[call.file], call.node).get(0, "dependency");
        if let Some(target) = target {
            let name = last_name(&self.files[call.file], target);
            return Some(if name.is_empty() { "inline" } else { name }.to_owned());
        }
        None
    }

    pub fn depended(&mut self, call: &Written<'a>) -> Depended<'a> {
        let file = &self.files[call.file];
        let Some(target) = Args::of(file, call.node).get(0, "dependency") else {
            return Depended::Unknown;
        };
        let mut ctx = self.context_of(call);
        match self.read_value(target, &mut ctx) {
            Val::Func(def, locals) => Depended::Function(def, locals),
            Val::Class(class) => Depended::Class(class),
            Val::Written(instance) if instance.node.kind() == "call" => self.instance(instance),
            _ => Depended::Unknown,
        }
    }

    /// `oauth2_scheme = OAuth2PasswordBearer(...)`, used as a dependency.
    fn instance(&mut self, instance: Written<'a>) -> Depended<'a> {
        let Some(function) = field(instance.node, "function") else {
            return Depended::Unknown;
        };
        let line = instance.node.start_position().row as u32 + 1;
        let mut ctx = self.context_of(&instance);
        match self.read_value(function, &mut ctx) {
            Val::Class(class) => Depended::Callable(class),
            Val::External(dotted) if dotted.starts_with("fastapi.security") => {
                let class = dotted.rsplit('.').next().unwrap_or_default();
                if let Some((_, location)) = API_KEYS.iter().find(|(n, _)| *n == class) {
                    let key = self.string_argument(&instance, "name");
                    return match key {
                        Some(key) => Depended::Scheme(*location, key, instance.file, line),
                        None => Depended::Unknown,
                    };
                }
                match SECURITY.iter().find(|(n, ..)| *n == class) {
                    Some((_, location, header)) => {
                        Depended::Scheme(*location, (*header).to_owned(), instance.file, line)
                    }
                    None => Depended::Unknown,
                }
            }
            _ => Depended::Unknown,
        }
    }

    pub fn read_dependency(
        &mut self,
        depended: Depended<'a>,
        path_names: &[String],
        read: &mut Read<'a>,
    ) {
        match depended {
            Depended::Function(def, locals) => {
                self.read_function(def, &locals, path_names, read);
            }
            Depended::Class(class) => match self.method_of(class, "__init__") {
                Some(init) => {
                    self.read_function(init, &Rc::default(), path_names, read);
                }
                None => {
                    if let Kind::Model(model) = self.class_kind(class, 0) {
                        self.model_query(model, read);
                    }
                }
            },
            Depended::Callable(class) => match self.method_of(class, "__call__") {
                Some(call) => self.read_function(call, &Rc::default(), path_names, read),
                None => read.closed = true,
            },
            Depended::Scheme(location, name, file, line) => {
                read.closed = true;
                read.push(name, location, file, line, Vec::new());
            }
            // Something is in front of the endpoint that cannot be seen.
            Depended::Unknown => read.closed = true,
        }
    }

    /// A method a class defines, itself or one of its bases.
    pub fn method_of(&mut self, class: Def<'a>, name: &str) -> Option<Def<'a>> {
        self.method_within(class, name, 0)
    }

    fn method_within(&mut self, class: Def<'a>, name: &str, depth: usize) -> Option<Def<'a>> {
        let body = field(class.node, "body")?;
        for statement in children(body) {
            let function = match statement.kind() {
                "decorated_definition" => field(statement, "definition"),
                "function_definition" => Some(statement),
                _ => None,
            };
            if let Some(function) = function
                && field(function, "name").is_some_and(|n| self.text(class.file, n) == name)
            {
                return Some(Def {
                    file: class.file,
                    node: function,
                });
            }
        }
        if depth > 4 {
            return None;
        }
        let bases = children(field(class.node, "superclasses")?);
        for base in bases {
            let mut ctx = Ctx::module(class.file);
            if let Val::Class(base) = self.read_value(base, &mut ctx)
                && base.node != class.node
                && let found @ Some(_) = self.method_within(base, name, depth + 1)
            {
                return found;
            }
        }
        None
    }

    fn model_query(&mut self, model: Def<'a>, read: &mut Read<'a>) {
        for field in self.fields(model) {
            read.push(
                field.name,
                ParamLocation::Query,
                field.file,
                field.line,
                Vec::new(),
            );
        }
    }

    /// Whether the function answers 401 or 403 somewhere: it refuses some callers.
    pub fn refuses(&self, def: Def<'a>) -> bool {
        let mut found = false;
        walk(def.node, &mut |node| {
            found |= match node.kind() {
                "integer" => matches!(self.text(def.file, node), "401" | "403"),
                "identifier" => {
                    let name = self.text(def.file, node);
                    [
                        "HTTP_401",
                        "HTTP_403",
                        "Unauthorized",
                        "Forbidden",
                        "UNAUTHORIZED",
                        "FORBIDDEN",
                    ]
                    .iter()
                    .any(|w| name.contains(w))
                }
                _ => false,
            };
            !found
        });
        found
    }

    /// The project functions a function calls by name.
    pub fn called_by(&mut self, def: Def<'a>) -> Vec<Def<'a>> {
        let mut calls = Vec::new();
        walk(def.node, &mut |node| {
            if node.kind() == "call"
                && let Some(function) = field(node, "function")
            {
                calls.push(function);
            }
            calls.len() < 200
        });
        let mut found = Vec::new();
        for function in calls {
            let mut ctx = Ctx::module(def.file);
            if let Val::Func(called, _) = self.read_value(function, &mut ctx) {
                found.push(called);
            }
        }
        found
    }
}
