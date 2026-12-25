//! What the fields of `BaseSettings` classes read from the environment.

use super::facts::{EnvKind, EnvRead, Facts};
use super::interp::{Ctx, Def, Interp};
use super::syntax::{Args, children, field, string_value, unwrapped};
use super::types::{Field, Kind, Scalar, assignments};
use tree_sitter::Node;

/// What a settings class says about the names of its variables.
#[derive(Default)]
struct Naming {
    prefix: String,
    case_sensitive: bool,
}

/// Every class of a file, those inside blocks too.
fn classes<'a>(node: Node<'a>, into: &mut Vec<Node<'a>>, depth: usize) {
    if depth > 64 {
        return;
    }
    for child in children(node) {
        match child.kind() {
            "class_definition" => into.push(child),
            "decorated_definition"
            | "block"
            | "if_statement"
            | "try_statement"
            | "else_clause"
            | "except_clause" => classes(child, into, depth + 1),
            _ => {}
        }
    }
}

/// `name = value` as one statement.
fn written(statement: Node<'_>) -> Option<(Node<'_>, Node<'_>)> {
    let assignment = *children(statement).first()?;
    (assignment.kind() == "assignment").then_some(())?;
    Some((field(assignment, "left")?, field(assignment, "right")?))
}

fn naming(interp: &Interp<'_>, class: Def<'_>) -> Naming {
    let mut naming = Naming::default();
    let source = &interp.files[class.file];
    let mut set = |name: &str, value: Node<'_>| match name {
        "env_prefix" => naming.prefix = string_value(source, value).unwrap_or_default(),
        "case_sensitive" => naming.case_sensitive = value.kind() == "true",
        _ => {}
    };
    // `model_config = SettingsConfigDict(env_prefix="APP_")`
    for (left, right, _) in assignments(class.node) {
        if source.text(left) != "model_config" {
            continue;
        }
        if let Some(call) = right.filter(|r| r.kind() == "call") {
            for (name, value) in Args::of(source, call).named {
                set(name, value);
            }
        }
    }
    // `class Config: env_prefix = "APP_"`
    if let Some(body) = field(class.node, "body") {
        for inner in children(body) {
            let config = inner.kind() == "class_definition"
                && field(inner, "name").is_some_and(|n| source.text(n) == "Config");
            let Some(body) = field(inner, "body").filter(|_| config) else {
                continue;
            };
            for (left, right) in children(body).into_iter().filter_map(written) {
                set(source.text(left), right);
            }
        }
    }
    naming
}

fn environment_kind(kind: &Kind<'_>) -> Option<EnvKind> {
    Some(match kind {
        Kind::Scalar(Scalar::Int | Scalar::Float) => EnvKind::Number,
        Kind::Scalar(Scalar::Bool) => EnvKind::Flag,
        Kind::Scalar(Scalar::Url) => EnvKind::Url,
        Kind::Scalar(Scalar::Email) => EnvKind::Email,
        Kind::List(_) => EnvKind::List,
        // Written as JSON, and `[]` is not an object.
        Kind::Dict | Kind::Model(_) => return None,
        _ => EnvKind::Text,
    })
}

fn read<'a>(
    interp: &mut Interp<'a>,
    naming: &Naming,
    field_: &Field<'a>,
) -> Option<(String, EnvRead)> {
    let annotation = field_.annotation?;
    let mut ctx = Ctx::module(field_.file);
    let annotation = interp.annotation(annotation, &mut ctx);
    let kind = environment_kind(&annotation.kind)?;
    let mut alias = None;
    let mut required = field_.default.is_none();
    let mut default = None;
    if let Some(written) = field_.default {
        let written = unwrapped(written);
        let source = &interp.files[field_.file];
        let call = (written.kind() == "call")
            .then(|| field(written, "function"))
            .flatten()
            .is_some_and(|f| source.text(f).ends_with("Field"));
        if call {
            let args = Args::of(source, written);
            alias = ["validation_alias", "alias"]
                .iter()
                .find_map(|n| args.named(n))
                .and_then(|a| string_value(source, a));
            let value = args.get(0, "default");
            required = args.named("default_factory").is_none()
                && value.is_none_or(|v| v.kind() == "ellipsis");
            default = value.and_then(|v| interp.literal(v, field_.file));
        } else {
            required = written.kind() == "ellipsis";
            default = interp.literal(written, field_.file);
        }
    }
    // A choice with no default still has to be one of them.
    if required && let Kind::Choices(values, _) = &annotation.kind {
        default = values.first().cloned();
    }
    let name = alias.unwrap_or_else(|| {
        let name = format!("{}{}", naming.prefix, field_.name);
        if naming.case_sensitive {
            name
        } else {
            name.to_uppercase()
        }
    });
    Some((
        name,
        EnvRead {
            kind,
            default,
            required,
        },
    ))
}

/// Adds the variables of settings classes to the facts of the file each is in.
pub(crate) fn add(interp: &mut Interp<'_>, facts: &mut [Facts]) {
    let files = interp.files;
    for (file, source) in files.iter().enumerate() {
        if !source.source.contains("Settings") {
            continue;
        }
        let mut found = Vec::new();
        classes(source.root(), &mut found, 0);
        for node in found {
            let class = Def { file, node };
            if !interp.descends_from(class, &["BaseSettings"], 0) {
                continue;
            }
            let naming = naming(interp, class);
            for field_ in interp.fields(class) {
                let Some((name, value)) = read(interp, &naming, &field_) else {
                    continue;
                };
                facts[file].env.entry(name).or_insert(value);
            }
        }
    }
}
