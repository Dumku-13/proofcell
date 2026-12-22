//! What the taint engine knows about an expression.

use pc_core::TraceStep;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use tree_sitter::Node;

/// Sink classes a value is still dangerous for. Sanitisers clear bits.
pub(crate) mod class {
    pub const SQL: u16 = 1;
    pub const SHELL: u16 = 1 << 1;
    pub const CODE: u16 = 1 << 2;
    pub const PATH: u16 = 1 << 3;
    pub const HTML: u16 = 1 << 4;
    pub const REDIRECT: u16 = 1 << 5;
    pub const SSRF: u16 = 1 << 6;
    pub const NOSQL: u16 = 1 << 7;
    pub const REQUIRE: u16 = 1 << 8;
    pub const REGEX: u16 = 1 << 9;
    pub const HEADER: u16 = 1 << 10;
    pub const ALL: u16 = (1 << 11) - 1;
}

const MAX_STEPS: usize = 14;
/// Caps how much fixed text a folded value can carry, so that repeated
/// concatenation (`a + a + a + ...`) cannot make it, or the comparisons that
/// read it, grow without bound.
const MAX_TEXT: usize = 64 * 1024;

/// Truncates `text` to [`MAX_TEXT`] bytes, on a UTF-8 boundary.
pub(crate) fn cap_text(mut text: String) -> String {
    if text.len() > MAX_TEXT {
        let mut end = MAX_TEXT;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
    text
}

#[derive(Debug, Clone)]
pub(crate) struct Taint {
    pub bits: u16,
    pub steps: Vec<TraceStep>,
    /// The request input it came from.
    pub source: String,
    /// The fixed text it has been combined with, to tell SQL or HTML apart.
    pub text: String,
    /// Went through `path.join` or `path.resolve`.
    pub resolved: bool,
    /// Still the whole `req.body`, `req.query` or `req.params` object.
    pub container: bool,
}

impl Taint {
    pub fn step(&mut self, step: TraceStep) {
        let repeat = self
            .steps
            .last()
            .is_some_and(|s| s.file == step.file && s.line == step.line);
        if !repeat && self.steps.len() < MAX_STEPS {
            self.steps.push(step);
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Module {
    /// A Node built-in or an npm package.
    Named(String),
    /// A project file, by index.
    File(usize),
}

#[derive(Debug, Clone, Default)]
pub(crate) enum Kind<'t> {
    #[default]
    Other,
    Request,
    Response {
        /// A non-HTML content type was set, so the body is not rendered.
        safe_type: bool,
    },
    Func(usize, Node<'t>),
    Object(Rc<BTreeMap<String, Val<'t>>>),
    Module(Module),
    /// A named member of a package, such as `exec` from `child_process`.
    Member(String, String),
    Literal(String),
    Regex(String),
    Array,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Val<'t> {
    pub taint: Option<Taint>,
    pub kind: Kind<'t>,
}

pub(crate) type Env<'t> = HashMap<String, Val<'t>>;

impl<'t> Val<'t> {
    pub fn of(kind: Kind<'t>) -> Self {
        Self { taint: None, kind }
    }

    pub fn tainted(taint: Option<Taint>) -> Self {
        Self {
            taint,
            kind: Kind::Other,
        }
    }

    pub fn has(&self, bit: u16) -> bool {
        self.taint.as_ref().is_some_and(|t| t.bits & bit != 0)
    }

    pub fn clear(mut self, bits: u16) -> Self {
        if let Some(t) = &mut self.taint {
            t.bits &= !bits;
        }
        if self.taint.as_ref().is_some_and(|t| t.bits == 0) {
            self.taint = None;
        }
        self
    }

    /// The fixed text in the value: a literal, or the literals mixed into it.
    pub fn text(&self) -> &str {
        match (&self.kind, &self.taint) {
            (Kind::Literal(s), _) => s,
            (_, Some(t)) => &t.text,
            _ => "",
        }
    }

    /// Either value could flow on from here.
    pub fn union(self, other: Val<'t>) -> Val<'t> {
        let taint = join(self.taint, other.taint);
        let kind = match (self.kind, other.kind) {
            (Kind::Other, k) => k,
            (k, _) => k,
        };
        Val { taint, kind }
    }
}

/// Combines the taint of two parts of one value.
pub(crate) fn join(a: Option<Taint>, b: Option<Taint>) -> Option<Taint> {
    match (a, b) {
        (Some(mut a), Some(b)) => {
            if a.bits == 0 {
                return Some(b);
            }
            a.bits |= b.bits;
            if a.text.len() < MAX_TEXT {
                a.text.push_str(&b.text);
            }
            a.text = cap_text(std::mem::take(&mut a.text));
            a.resolved |= b.resolved;
            a.container &= b.container;
            Some(a)
        }
        (a, b) => a.or(b),
    }
}

/// Both branches of a condition have run: keep what either could hold.
pub(crate) fn merge<'t>(mut a: Env<'t>, b: Env<'t>) -> Env<'t> {
    for (key, value) in b {
        match a.remove(&key) {
            Some(existing) => a.insert(key, existing.union(value)),
            None => a.insert(key, value),
        };
    }
    a
}
