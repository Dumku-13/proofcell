//! What a type annotation says about an input: its kind, its markers (`Query(...)`,
//! `Depends(...)`) and, for models and enums, their fields and values.

use super::interp::{Ctx, Def, Interp, Val, Written};
use super::syntax::{Args, children, field, last_name, string_value, unwrapped};
use tree_sitter::Node;

const MAX_DEPTH: usize = 10;
const MAX_FIELDS: usize = 100;
const MAX_CHOICES: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Scalar {
    Str,
    Int,
    Float,
    Bool,
    Uuid,
    Email,
    Url,
    Date,
    DateTime,
    Other,
}

#[derive(Clone)]
pub(crate) enum Kind<'a> {
    Scalar(Scalar),
    /// `Literal` or `Enum`: the values, and for an enum the names they have in the code.
    Choices(Vec<String>, Vec<String>),
    /// A Pydantic model, dataclass or the like.
    Model(Def<'a>),
    List(Box<Kind<'a>>),
    Dict,
    Upload,
    Request,
    /// Filled in by the framework: `Response`, `BackgroundTasks`, `WebSocket`.
    Framework,
    Unknown,
}

pub(crate) struct Annotation<'a> {
    pub kind: Kind<'a>,
    /// Calls found in `Annotated[...]`.
    pub markers: Vec<Written<'a>>,
}

impl Annotation<'_> {
    fn of(kind: Kind<'_>) -> Annotation<'_> {
        Annotation {
            kind,
            markers: Vec::new(),
        }
    }
}

/// One field of a model.
pub(crate) struct Field<'a> {
    pub name: String,
    pub file: usize,
    pub line: u32,
    pub annotation: Option<Node<'a>>,
    pub default: Option<Node<'a>>,
}

pub(crate) fn scalar_of(name: &str) -> Option<Scalar> {
    Some(match name {
        "str" | "constr" | "SecretStr" | "StrictStr" | "bytes" => Scalar::Str,
        "int" | "conint" | "PositiveInt" | "NonNegativeInt" | "NegativeInt" | "StrictInt" => {
            Scalar::Int
        }
        "float" | "confloat" | "Decimal" | "PositiveFloat" | "StrictFloat" | "condecimal" => {
            Scalar::Float
        }
        "bool" | "StrictBool" => Scalar::Bool,
        "UUID" | "UUID4" | "UUID1" => Scalar::Uuid,
        "EmailStr" | "NameEmail" => Scalar::Email,
        "HttpUrl" | "AnyUrl" | "AnyHttpUrl" | "Url" => Scalar::Url,
        "date" => Scalar::Date,
        "datetime" | "AwareDatetime" | "NaiveDatetime" => Scalar::DateTime,
        "time" | "timedelta" | "Any" | "object" => Scalar::Other,
        _ => return None,
    })
}

fn kind_of_name<'a>(name: &str) -> Kind<'a> {
    if let Some(scalar) = scalar_of(name) {
        return Kind::Scalar(scalar);
    }
    match name {
        "dict" | "Dict" | "Mapping" => Kind::Dict,
        "list" | "List" | "set" | "Set" | "tuple" | "Tuple" | "Sequence" | "frozenset"
        | "Iterable" => Kind::List(Box::new(Kind::Unknown)),
        "UploadFile" => Kind::Upload,
        "Request" | "HTTPConnection" => Kind::Request,
        "Response" | "BackgroundTasks" | "WebSocket" | "SecurityScopes" => Kind::Framework,
        _ => Kind::Unknown,
    }
}

/// `head[a, b]`, written as a type or as an expression.
fn subscripted<'a>(node: Node<'a>) -> Option<(Node<'a>, Vec<Node<'a>>)> {
    match node.kind() {
        "generic_type" => {
            let parts = children(node);
            let head = *parts.first()?;
            let list = parts.get(1)?;
            let args = children(*list).into_iter().map(unwrapped).collect();
            Some((head, args))
        }
        "subscript" => {
            let head = field(node, "value")?;
            let mut cursor = node.walk();
            let args = node
                .children_by_field_name("subscript", &mut cursor)
                .map(unwrapped)
                .collect();
            Some((head, args))
        }
        _ => None,
    }
}

impl<'a> Interp<'a> {
    pub fn annotation(&mut self, node: Node<'a>, ctx: &mut Ctx<'a>) -> Annotation<'a> {
        self.annotation_within(node, ctx, 0)
    }

    fn annotation_within(
        &mut self,
        node: Node<'a>,
        ctx: &mut Ctx<'a>,
        depth: usize,
    ) -> Annotation<'a> {
        if depth > MAX_DEPTH || self.too_deep() {
            return Annotation::of(Kind::Unknown);
        }
        let node = unwrapped(node);
        if let Some((head, args)) = subscripted(node) {
            return self.generic(head, &args, ctx, depth);
        }
        match node.kind() {
            "identifier" | "attribute" => self.named_type(node, ctx, depth),
            // A forward reference: `"User"`.
            "string" => {
                let text = string_value(&self.files[ctx.file], node).unwrap_or_default();
                match self.globals[ctx.file].get(text.as_str()) {
                    Some(Val::Class(class)) => Annotation::of(self.class_kind(*class, 0)),
                    _ => Annotation::of(kind_of_name(&text)),
                }
            }
            "binary_operator" | "union_type" => {
                let parts = children(node);
                let value = parts
                    .iter()
                    .map(|p| unwrapped(*p))
                    .find(|p| p.kind() != "none");
                value.map_or(Annotation::of(Kind::Unknown), |v| {
                    self.annotation_within(v, ctx, depth + 1)
                })
            }
            // `constr(min_length=2)`, `conint(ge=1)`.
            "call" => Annotation::of(kind_of_name(last_name(&self.files[ctx.file], node))),
            _ => Annotation::of(Kind::Unknown),
        }
    }

    fn named_type(&mut self, node: Node<'a>, ctx: &mut Ctx<'a>, depth: usize) -> Annotation<'a> {
        let name = last_name(&self.files[ctx.file], node);
        match self.read_value(node, ctx) {
            Val::Class(class) => Annotation::of(self.class_kind(class, 0)),
            // `CurrentUser = Annotated[User, Depends(current_user)]`, perhaps elsewhere.
            Val::Written(alias) => {
                let mut there = self.context_of(&alias);
                self.annotation_within(alias.node, &mut there, depth + 1)
            }
            Val::External(dotted) => {
                let name = dotted.rsplit('.').next().unwrap_or_default();
                Annotation::of(kind_of_name(name))
            }
            _ => Annotation::of(kind_of_name(name)),
        }
    }

    fn generic(
        &mut self,
        head: Node<'a>,
        args: &[Node<'a>],
        ctx: &mut Ctx<'a>,
        depth: usize,
    ) -> Annotation<'a> {
        let name = last_name(&self.files[ctx.file], head);
        let first = args.first().copied();
        match name {
            "Annotated" => {
                let mut found = first.map_or(Annotation::of(Kind::Unknown), |t| {
                    self.annotation_within(t, ctx, depth + 1)
                });
                for marker in args.iter().skip(1) {
                    if marker.kind() == "call" {
                        found.markers.push(self.written(*marker, ctx));
                    } else if let Val::Written(w) = self.read_value(*marker, ctx)
                        && w.node.kind() == "call"
                    {
                        found.markers.push(w);
                    }
                }
                found
            }
            "Optional" | "Required" | "NotRequired" => first
                .map_or(Annotation::of(Kind::Unknown), |t| {
                    self.annotation_within(t, ctx, depth + 1)
                }),
            "Union" => {
                let value = args.iter().find(|a| a.kind() != "none").copied();
                value.map_or(Annotation::of(Kind::Unknown), |t| {
                    self.annotation_within(t, ctx, depth + 1)
                })
            }
            "Literal" => {
                let values = args
                    .iter()
                    .filter_map(|a| self.literal(*a, ctx.file))
                    .take(MAX_CHOICES)
                    .collect();
                Annotation::of(Kind::Choices(values, Vec::new()))
            }
            "list" | "List" | "set" | "Set" | "Sequence" | "tuple" | "Tuple" | "frozenset" => {
                let inner = first.map_or(Kind::Unknown, |t| {
                    self.annotation_within(t, ctx, depth + 1).kind
                });
                Annotation::of(Kind::List(Box::new(inner)))
            }
            // A generic model: `Page[Item]`.
            _ => {
                let mut found = self.annotation_within(head, ctx, depth + 1);
                if matches!(found.kind, Kind::Unknown) {
                    found.kind = kind_of_name(name);
                }
                found
            }
        }
    }

    /// A literal value as a request would carry it.
    pub fn literal(&self, node: Node<'a>, file: usize) -> Option<String> {
        let node = unwrapped(node);
        match node.kind() {
            "string" | "concatenated_string" => string_value(&self.files[file], node),
            "integer" | "float" => {
                let text = self.text(file, node);
                text.chars()
                    .all(|c| c.is_ascii_digit() || c == '.')
                    .then(|| text.to_owned())
            }
            "true" => Some("true".to_owned()),
            "false" => Some("false".to_owned()),
            "unary_operator" => {
                let text = self.text(file, node);
                let inner = field(node, "argument")?;
                (text.starts_with('-') && inner.kind() == "integer").then(|| text.to_owned())
            }
            _ => None,
        }
    }

    fn base_names(&mut self, class: Def<'a>) -> Vec<(String, Option<Def<'a>>)> {
        let Some(bases) = field(class.node, "superclasses") else {
            return Vec::new();
        };
        children(bases)
            .into_iter()
            .filter(|b| b.kind() != "keyword_argument")
            .map(|base| {
                // `BaseModel, Generic[T]` and `Base[T]`.
                let base = subscripted(base).map_or(base, |(head, _)| head);
                let written = last_name(&self.files[class.file], base).to_owned();
                let mut ctx = Ctx::module(class.file);
                match self.read_value(base, &mut ctx) {
                    Val::Class(def) if def.node != class.node => (written, Some(def)),
                    Val::External(d) => (d.rsplit('.').next().unwrap_or_default().to_owned(), None),
                    _ => (written, None),
                }
            })
            .collect()
    }

    /// Whether `class` descends from a class of one of these names, itself not counted.
    pub fn descends_from(&mut self, class: Def<'a>, names: &[&str], depth: usize) -> bool {
        self.base_names(class)
            .into_iter()
            .any(|(name, def)| match def {
                Some(def) => depth < 6 && self.descends_from(def, names, depth + 1),
                None => names.contains(&name.as_str()),
            })
    }

    fn is_dataclass(&self, class: Def<'a>) -> bool {
        let decorated = class.node.parent();
        decorated
            .filter(|p| p.kind() == "decorated_definition")
            .is_some_and(|p| {
                children(p).into_iter().any(|d| {
                    d.kind() == "decorator"
                        && children(d)
                            .first()
                            .is_some_and(|e| last_name(&self.files[class.file], *e) == "dataclass")
                })
            })
    }

    pub fn class_kind(&mut self, class: Def<'a>, depth: usize) -> Kind<'a> {
        const ENUMS: [&str; 5] = ["Enum", "IntEnum", "StrEnum", "Flag", "IntFlag"];
        const MODELS: [&str; 6] = [
            "BaseModel",
            "SQLModel",
            "RootModel",
            "GenericModel",
            "TypedDict",
            "NamedTuple",
        ];
        if self.descends_from(class, &ENUMS, depth) {
            let (values, names) = self.enum_members(class);
            return Kind::Choices(values, names);
        }
        if self.is_dataclass(class) || self.descends_from(class, &MODELS, depth) {
            return Kind::Model(class);
        }
        // `class Sku(str):` and the like.
        let bases = self.base_names(class);
        let scalar = bases.iter().find_map(|(name, _)| scalar_of(name));
        scalar.map_or(Kind::Unknown, Kind::Scalar)
    }

    fn enum_members(&mut self, class: Def<'a>) -> (Vec<String>, Vec<String>) {
        let mut values = Vec::new();
        let mut names = Vec::new();
        for (left, right, _) in assignments(class.node) {
            let name = self.text(class.file, left);
            if name.starts_with('_') || values.len() >= MAX_CHOICES {
                continue;
            }
            if let Some(value) = right.and_then(|r| self.literal(r, class.file)) {
                values.push(value);
                names.push(name.to_owned());
            }
        }
        (values, names)
    }

    /// The fields of a model, those of its bases first; a field written again replaces.
    pub fn fields(&mut self, class: Def<'a>) -> Vec<Field<'a>> {
        let mut fields = Vec::new();
        self.collect_fields(class, &mut fields, 0);
        fields.truncate(MAX_FIELDS);
        fields
    }

    fn collect_fields(&mut self, class: Def<'a>, into: &mut Vec<Field<'a>>, depth: usize) {
        if depth > 5 {
            return;
        }
        let bases = self.base_names(class);
        for (_, base) in bases.into_iter().rev() {
            if let Some(base) = base {
                self.collect_fields(base, into, depth + 1);
            }
        }
        for (left, right, annotation) in assignments(class.node) {
            let name = self.text(class.file, left);
            let kept = annotation.filter(|a| {
                let written = self.text(class.file, *a);
                !written.starts_with("ClassVar")
            });
            if name.starts_with('_') || name == "model_config" || kept.is_none() {
                continue;
            }
            let field = Field {
                name: name.to_owned(),
                file: class.file,
                line: left.start_position().row as u32 + 1,
                annotation: kept,
                default: right,
            };
            match into.iter_mut().find(|f| f.name == field.name) {
                Some(earlier) => *earlier = field,
                None => into.push(field),
            }
        }
    }

    /// The string argument of a call, such as `alias="x"`.
    pub fn string_argument(&mut self, call: &Written<'a>, name: &str) -> Option<String> {
        let args = Args::of(&self.files[call.file], call.node);
        let value = args.named(name)?;
        let mut ctx = self.context_of(call);
        match self.read_value(value, &mut ctx) {
            Val::Str(text) => Some(text.to_string()),
            _ => None,
        }
    }
}

/// `name = value` and `name: type = value` in a class body: name, value, type.
pub(crate) fn assignments<'a>(
    class: Node<'a>,
) -> Vec<(Node<'a>, Option<Node<'a>>, Option<Node<'a>>)> {
    let Some(body) = field(class, "body") else {
        return Vec::new();
    };
    children(body)
        .into_iter()
        .filter_map(|statement| {
            let assignment = *children(statement).first()?;
            if assignment.kind() != "assignment" {
                return None;
            }
            let left = field(assignment, "left").filter(|l| l.kind() == "identifier")?;
            Some((left, field(assignment, "right"), field(assignment, "type")))
        })
        .collect()
}
