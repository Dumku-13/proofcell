//! Builds requests for the endpoint and finds one that works: the baseline every
//! detector compares against.

use super::response::{missing_file, shape};
use super::runner::{Meta, Reply, Runner, Stop};
use super::values::{self, Values};
use pc_core::{Endpoint, HttpRequest, Identity, ParamLocation, ProjectConfig, Role, Sample, Suite};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

/// The most requests spent looking for values the app accepts.
const MAX_OTHER_REQUESTS: usize = 12;

const ENCODE: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

pub(crate) fn encode(text: &str) -> String {
    utf8_percent_encode(text, ENCODE).to_string()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Input {
    pub name: String,
    pub location: ParamLocation,
}

impl Input {
    pub fn place(&self) -> &'static str {
        match self.location {
            ParamLocation::Path => "path",
            ParamLocation::Query => "query",
            ParamLocation::Body => "body",
            ParamLocation::Header => "header",
            ParamLocation::Cookie => "cookie",
            ParamLocation::File => "file",
        }
    }

    /// `query:q`, used in fingerprints.
    pub fn key(&self) -> String {
        format!("{}:{}", self.place(), self.name)
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Spec {
    method: String,
    template: String,
    pub path: BTreeMap<String, String>,
    pub query: Vec<(String, String)>,
    pub headers: BTreeMap<String, String>,
    pub cookies: BTreeMap<String, String>,
    pub body: Option<Value>,
    /// The name of the file in each upload field. The endpoint then gets a form, not JSON.
    pub files: Option<BTreeMap<String, String>>,
    /// The endpoint takes the body's fields from a form (FastAPI's `Form`), so they are sent
    /// url-encoded; multipart if it also takes a file.
    urlencoded: bool,
    /// Sent instead of `body`, with this content type.
    pub raw_body: Option<(String, String)>,
    /// Key of the input that was replaced or left out last.
    pub changed: Option<String>,
}

/// The parameter names in an Express path, in order.
pub(crate) fn path_params(template: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut chars = template.chars().peekable();
    while let Some(c) = chars.next() {
        if c != ':' && c != '*' {
            continue;
        }
        let mut name = String::new();
        while let Some(&n) = chars.peek() {
            if !(n.is_ascii_alphanumeric() || n == '_') {
                break;
            }
            name.push(n);
            chars.next();
        }
        if !name.is_empty() {
            names.push(name);
        }
    }
    names
}

fn fill_path(template: &str, values: &BTreeMap<String, String>) -> String {
    let mut out = String::new();
    let mut chars = template.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            ':' | '*' => {
                let mut name = String::new();
                while let Some(&n) = chars.peek() {
                    if !(n.is_ascii_alphanumeric() || n == '_') {
                        break;
                    }
                    name.push(n);
                    chars.next();
                }
                if chars.peek() == Some(&'?') {
                    chars.next();
                }
                let value = values.get(&name).map_or("1", String::as_str);
                out.push_str(&encode(value));
            }
            '{' | '}' | '?' => {}
            other => out.push(other),
        }
    }
    if !out.starts_with('/') {
        out.insert(0, '/');
    }
    out
}

pub(crate) fn guess(name: &str) -> String {
    let n = name.to_ascii_lowercase();
    let has = |s: &str| n.contains(s);
    if n.ends_with("id") || has("page") || has("limit") || has("count") || has("num") {
        "1".into()
    } else if has("email") {
        "tester@example.com".into()
    } else if has("password") {
        "Passw0rd!".into()
    } else if has("url") || has("uri") || has("link") {
        "http://example.com/".into()
    } else {
        "test".into()
    }
}

fn set_nested(root: &mut Value, dotted: &str, value: Option<Value>) {
    let mut node = root;
    let mut parts = dotted.split('.').peekable();
    while let Some(part) = parts.next() {
        if !node.is_object() {
            *node = Value::Object(Map::new());
        }
        let Value::Object(map) = node else { return };
        if parts.peek().is_none() {
            match value {
                Some(v) => {
                    map.insert(part.to_owned(), v);
                }
                None => {
                    map.remove(part);
                }
            }
            return;
        }
        node = map.entry(part.to_owned()).or_insert(Value::Null);
    }
}

fn get_nested<'v>(root: &'v Value, dotted: &str) -> Option<&'v Value> {
    dotted
        .split('.')
        .try_fold(root, |node, part| node.get(part))
}

fn text_of(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

const BOUNDARY: &str = "----proofcell-form-7d1f0c52";
/// The name of an uploaded file where the sample gives none.
const FILE_NAME: &str = "test.txt";

/// The fields of a form, in order. A list is its values under the same name, which is how
/// FastAPI reads one; anything else that is not text is written as JSON.
fn form_fields(fields: Option<&Value>, lists: bool) -> Vec<(&str, String)> {
    let mut out = Vec::new();
    for (name, value) in fields.and_then(Value::as_object).into_iter().flatten() {
        match value {
            Value::Array(items) if lists => {
                out.extend(items.iter().map(|item| (name.as_str(), text_of(item))));
            }
            other => out.push((name.as_str(), text_of(other))),
        }
    }
    out
}

fn urlencoded(fields: Option<&Value>) -> String {
    let pairs: Vec<String> = form_fields(fields, true)
        .iter()
        .map(|(name, value)| format!("{}={}", encode(name), encode(value)))
        .collect();
    pairs.join("&")
}

/// A form as a browser sends it. The files hold a line of text; their type follows their name.
fn multipart(fields: Option<&Value>, lists: bool, files: &BTreeMap<String, String>) -> String {
    let quoted = |name: &str| {
        name.replace('"', "%22")
            .replace('\r', "%0D")
            .replace('\n', "%0A")
    };
    let mut form = String::new();
    for (name, value) in form_fields(fields, lists) {
        form.push_str(&format!(
            "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{}\"\r\n\r\n{value}\r\n",
            quoted(name)
        ));
    }
    for (name, file) in files {
        let extension = file.rsplit('.').next().unwrap_or_default();
        let kind = match extension.to_ascii_lowercase().as_str() {
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "gif" => "image/gif",
            "svg" => "image/svg+xml",
            "pdf" => "application/pdf",
            "json" => "application/json",
            "xml" => "application/xml",
            "csv" => "text/csv",
            _ => "text/plain",
        };
        form.push_str(&format!(
            "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{}\"; filename=\"{}\"\r\nContent-Type: {kind}\r\n\r\nproofcell test file\n\r\n",
            quoted(name),
            quoted(file)
        ));
    }
    form.push_str(&format!("--{BOUNDARY}--\r\n"));
    form
}

impl Spec {
    /// Whether the endpoint gets a form, so that JSON would say nothing about it.
    pub fn is_form(&self) -> bool {
        self.files.is_some() || self.urlencoded
    }

    pub fn method(&self) -> &str {
        &self.method
    }

    pub fn build(&self) -> HttpRequest {
        let mut path = fill_path(&self.template, &self.path);
        if !self.query.is_empty() {
            let query: Vec<String> = self
                .query
                .iter()
                .map(|(k, v)| format!("{}={}", encode(k), encode(v)))
                .collect();
            path.push('?');
            path.push_str(&query.join("&"));
        }
        let mut headers = self.headers.clone();
        if !self.cookies.is_empty() {
            let cookies: Vec<String> = self
                .cookies
                .iter()
                .map(|(k, v)| format!("{k}={}", encode(v)))
                .collect();
            headers.insert("cookie".into(), cookies.join("; "));
        }
        let body = match (&self.raw_body, &self.body) {
            (None, fields) if let Some(files) = &self.files => {
                let kind = format!("multipart/form-data; boundary={BOUNDARY}");
                headers.insert("content-type".into(), kind);
                Some(multipart(fields.as_ref(), self.urlencoded, files))
            }
            (None, fields)
                if self.urlencoded && !matches!(self.method.as_str(), "GET" | "HEAD") =>
            {
                let kind = "application/x-www-form-urlencoded".into();
                headers.insert("content-type".into(), kind);
                Some(urlencoded(fields.as_ref()))
            }
            (Some((kind, text)), _) => {
                headers.insert("content-type".into(), kind.clone());
                Some(text.clone())
            }
            (None, Some(value)) => {
                headers
                    .entry("content-type".into())
                    .or_insert_with(|| "application/json".into());
                Some(value.to_string())
            }
            (None, None) => None,
        };
        HttpRequest {
            method: self.method.clone(),
            path,
            headers,
            body,
        }
    }

    /// The baseline value of an input, as text.
    pub fn value(&self, input: &Input) -> String {
        match input.location {
            ParamLocation::Path => self.path.get(&input.name).cloned(),
            ParamLocation::Query => self
                .query
                .iter()
                .find(|(k, _)| *k == input.name)
                .map(|(_, v)| v.clone()),
            ParamLocation::Body => self
                .body
                .as_ref()
                .and_then(|b| get_nested(b, &input.name))
                .map(text_of),
            ParamLocation::Header => self.headers.get(&input.name.to_ascii_lowercase()).cloned(),
            ParamLocation::Cookie => self.cookies.get(&input.name).cloned(),
            ParamLocation::File => self
                .files
                .as_ref()
                .and_then(|f| f.get(&input.name))
                .cloned(),
        }
        .unwrap_or_else(|| guess(&input.name))
    }

    /// A copy with one input replaced. Only body fields keep a non-string value.
    pub fn with(&self, input: &Input, value: impl Into<Value>) -> Spec {
        let value = value.into();
        let mut spec = self.clone();
        spec.changed = Some(input.key());
        match input.location {
            ParamLocation::Path => {
                spec.path.insert(input.name.clone(), text_of(&value));
            }
            ParamLocation::Query => {
                spec.query.retain(|(k, _)| *k != input.name);
                spec.query.push((input.name.clone(), text_of(&value)));
            }
            ParamLocation::Body => {
                let body = spec.body.get_or_insert_with(|| Value::Object(Map::new()));
                set_nested(body, &input.name, Some(value));
            }
            ParamLocation::Header => {
                spec.headers
                    .insert(input.name.to_ascii_lowercase(), text_of(&value));
            }
            ParamLocation::Cookie => {
                spec.cookies.insert(input.name.clone(), text_of(&value));
            }
            ParamLocation::File => {
                let files = spec.files.get_or_insert_default();
                files.insert(input.name.clone(), text_of(&value));
            }
        }
        spec
    }

    /// A copy without one input. Path params cannot be removed.
    pub fn without(&self, input: &Input) -> Spec {
        let mut spec = self.clone();
        spec.changed = Some(input.key());
        match input.location {
            ParamLocation::Path => {}
            ParamLocation::Query => spec.query.retain(|(k, _)| *k != input.name),
            ParamLocation::Body => {
                if let Some(body) = &mut spec.body {
                    set_nested(body, &input.name, None);
                }
            }
            ParamLocation::Header => {
                spec.headers.remove(&input.name.to_ascii_lowercase());
            }
            ParamLocation::Cookie => {
                spec.cookies.remove(&input.name);
            }
            ParamLocation::File => {
                if let Some(files) = &mut spec.files {
                    files.remove(&input.name);
                }
            }
        }
        spec
    }
}

/// Header names that carry credentials for any identity.
pub(crate) fn credential_headers(config: &ProjectConfig) -> BTreeSet<String> {
    let mut names: BTreeSet<String> = ["authorization", "cookie"]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
    names.extend(
        config
            .identities
            .iter()
            .flat_map(|i| i.headers.keys())
            .map(|k| k.to_ascii_lowercase()),
    );
    names
}

fn is_admin_word(text: &str) -> bool {
    text.to_ascii_lowercase().contains("admin")
}

/// Whether a middleware name reads like an authentication check.
pub(crate) fn is_auth_middleware(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    // These load or protect a session; they turn nobody away for not having one.
    let last = n.rsplit('.').next().unwrap_or(&n);
    if ["session", "expresssession", "cookiesession", "initialize"].contains(&last)
        || n.contains("csrf")
        || n.contains("xsrf")
    {
        return false;
    }
    // `author` is not authentication.
    let n = n.replace("author_", "").replace("authors", "");
    [
        "auth",
        "login",
        "loggedin",
        "session",
        "jwt",
        "token",
        "protect",
        "verify",
        "guard",
        "requireuser",
        "require_user",
        "passport",
        "admin",
        "role",
        "permission",
    ]
    .iter()
    .any(|w| n.contains(w))
}

/// Where people without a session go to get one.
fn is_sign_in(endpoint: &Endpoint) -> bool {
    let last = endpoint.path.rsplit('/').next().unwrap_or_default();
    let last = last.to_ascii_lowercase().replace(['-', '_'], "");
    ["login", "signin", "signup", "register"].contains(&last.as_str())
}

/// The middlewares of `endpoint` that read like an authentication check. One that also runs
/// when people sign in cannot be a check: nobody would ever get in.
pub(crate) fn guards<'a>(
    endpoint: &'a Endpoint,
    all: &'a [Endpoint],
) -> impl Iterator<Item = &'a str> {
    endpoint
        .middlewares
        .iter()
        .filter(|m| is_auth_middleware(m))
        .filter(|m| {
            !all.iter()
                .any(|e| is_sign_in(e) && e.middlewares.contains(m))
        })
        .map(String::as_str)
}

/// The least-privileged role that should reach the endpoint, and how we know.
pub(crate) fn required_role(
    endpoint: &Endpoint,
    all: &[Endpoint],
    config: &ProjectConfig,
) -> Option<(Role, &'static str)> {
    if let Some(role) = config.access.get(&endpoint.id) {
        return Some((*role, "proofcell.json"));
    }
    if endpoint.path.split('/').any(is_admin_word) {
        return Some((Role::Admin, "guessed from the path"));
    }
    if guards(endpoint, all).any(is_admin_word) {
        return Some((Role::Admin, "guessed from middleware names"));
    }
    if guards(endpoint, all).next().is_some() {
        return Some((Role::User, "guessed from middleware names"));
    }
    None
}

pub(crate) fn identity(config: &ProjectConfig, role: Role) -> Option<&Identity> {
    config.identities.iter().find(|i| i.role == role)
}

/// Every input the endpoint takes, from the analysis, the path and the sample.
/// Headers that decide how the server reads the rest of the request. A made-up value would
/// hide the body from the app, so they are never an input.
const FRAMING_HEADERS: [&str; 8] = [
    "connection",
    "content-encoding",
    "content-length",
    "content-type",
    "expect",
    "te",
    "transfer-encoding",
    "upgrade",
];

/// Headers a made-up value of which can get an ordinary request refused or answered
/// differently. They are tested, but left out of the ordinary request.
const TELLING_HEADERS: [&str; 10] = [
    "accept",
    "accept-encoding",
    "accept-language",
    "host",
    "if-modified-since",
    "if-none-match",
    "origin",
    "range",
    "referer",
    "x-http-method-override",
];

pub(crate) fn inputs(endpoint: &Endpoint, sample: &Sample) -> Vec<Input> {
    let mut out: Vec<Input> = Vec::new();
    let mut add = |name: &str, location| {
        let input = Input {
            name: name.to_owned(),
            location,
        };
        if !out.contains(&input) {
            out.push(input);
        }
    };
    for name in path_params(&endpoint.path) {
        add(&name, ParamLocation::Path);
    }
    for p in &endpoint.params {
        let name = p.name.to_ascii_lowercase();
        if p.location != ParamLocation::Header || !FRAMING_HEADERS.contains(&name.as_str()) {
            add(&p.name, p.location);
        }
    }
    for name in sample.query.keys() {
        add(name, ParamLocation::Query);
    }
    if let Some(Value::Object(map)) = &sample.body {
        let is_file = |name: &str| {
            let mut params = endpoint.params.iter();
            params.any(|p| p.location == ParamLocation::File && p.name == name)
        };
        for name in map.keys().filter(|name| !is_file(name)) {
            add(name, ParamLocation::Body);
        }
    }
    out
}

/// The request as `who` would make it: their credentials and their own resources.
pub(crate) fn spec_for(
    endpoint: &Endpoint,
    config: &ProjectConfig,
    who: Option<&Identity>,
) -> Spec {
    spec_with_values(endpoint, config, who, &Values::new())
}

/// `spec_for`, with `values` wherever a value would otherwise be made up.
pub(crate) fn spec_with_values(
    endpoint: &Endpoint,
    config: &ProjectConfig,
    who: Option<&Identity>,
    values: &Values,
) -> Spec {
    let sample = config
        .samples
        .get(&endpoint.id)
        .cloned()
        .unwrap_or_default();
    let method = match endpoint.method.to_ascii_uppercase().as_str() {
        "ALL" => "GET".to_owned(),
        other => other.to_owned(),
    };
    let mut spec = Spec {
        method,
        template: endpoint.path.clone(),
        body: sample.body.clone(),
        urlencoded: endpoint
            .params
            .iter()
            .any(|p| p.location == ParamLocation::Body && p.form),
        ..Spec::default()
    };
    for name in path_params(&endpoint.path) {
        let input = Input {
            name: name.clone(),
            location: ParamLocation::Path,
        };
        let value = who
            .and_then(|i| i.owns.get(&name))
            .or_else(|| sample.params.get(&name))
            .cloned()
            .unwrap_or_else(|| {
                values
                    .get(&input.key())
                    .map_or_else(|| guess(&name), text_of)
            });
        spec.path.insert(name, value);
    }
    for input in inputs(endpoint, &sample) {
        match input.location {
            ParamLocation::Query => {
                let value = sample.query.get(&input.name).cloned().unwrap_or_else(|| {
                    let other = values.get(&input.key());
                    other.map_or_else(|| guess(&input.name), text_of)
                });
                spec.query.push((input.name, value));
            }
            ParamLocation::Body => {
                let body = spec.body.get_or_insert_with(|| Value::Object(Map::new()));
                if get_nested(body, &input.name).is_none() && sample.body.is_none() {
                    let other = values.get(&input.key()).cloned();
                    let value = other.unwrap_or_else(|| guess(&input.name).into());
                    set_nested(body, &input.name, Some(value));
                }
            }
            ParamLocation::Header => {
                let name = input.name.to_ascii_lowercase();
                if !credential_headers(config).contains(&name)
                    && !TELLING_HEADERS.contains(&name.as_str())
                {
                    spec.headers.insert(name, guess(&input.name));
                }
            }
            ParamLocation::Cookie => {
                spec.cookies.insert(input.name.clone(), guess(&input.name));
            }
            // The sample names a file like any other field of the body.
            ParamLocation::File => {
                let mut given = None;
                if let Some(Value::Object(fields)) = &mut spec.body {
                    given = fields.remove(&input.name);
                }
                let name = given.map_or_else(|| FILE_NAME.to_owned(), |name| text_of(&name));
                let files = spec.files.get_or_insert_default();
                files.insert(input.name, name);
            }
            ParamLocation::Path => {}
        }
    }
    for (name, value) in &sample.headers {
        spec.headers
            .insert(name.to_ascii_lowercase(), value.clone());
    }
    for (name, value) in who.map(|i| &i.headers).into_iter().flatten() {
        spec.headers
            .insert(name.to_ascii_lowercase(), value.clone());
    }
    spec
}

pub(crate) struct Baseline {
    pub spec: Spec,
    pub identity: Option<Role>,
    pub reply: Reply,
    pub inputs: Vec<Input>,
    /// Header-location inputs analysis found but left out of `inputs`,
    /// because each carries this identity's own sign-in credential (see
    /// `establish`) rather than being a fuzzable input. Never empty only
    /// when it exactly accounts for every input analysis found.
    pub excluded_credential_headers: Vec<String>,
    /// What replaced made-up values so that the ordinary request was accepted.
    pub values: Values,
    /// Some identity got a successful answer.
    pub ok: bool,
    /// Two identical requests gave the same answer.
    pub stable: bool,
}

/// Whether other values could change this answer. A sign-in that is missing or refused, a
/// rate limit and a file the sandbox does not have stay what they are.
fn about_the_values(reply: &Reply) -> bool {
    match reply.status() {
        400 | 403 | 404 | 406 | 409 | 422 => true,
        500.. => {
            missing_file(reply.body()).is_none() && missing_file(&reply.logs.join("\n")).is_none()
        }
        _ => false,
    }
}

/// What the user can do about an endpoint that refuses the ordinary request.
fn refused(reply: Option<&Reply>, no_identities: bool) -> String {
    let status = reply.map_or(0, Reply::status);
    let missing = reply.filter(|_| status >= 500).and_then(|reply| {
        let logs = reply.logs.join("\n");
        missing_file(reply.body())
            .or_else(|| missing_file(&logs))
            .map(str::to_owned)
    });
    if let Some(file) = missing {
        return format!(
            "the app failed (status {status}) because `{file}` is not in the sandbox. If the project makes it when it is built, build the project and copy it again. If the app only needs it to be there, name it under `placeholders` in the project settings"
        );
    }
    match status {
        0 => "the endpoint did not answer the ordinary request".into(),
        401 | 403 if no_identities => format!(
            "the ordinary request was refused (status {status}). If the endpoint needs a signed-in user, add one under `identities` in the project settings; if it checks a password itself, add a request that works under `samples`"
        ),
        401 | 403 => format!(
            "every identity was refused (status {status}). Check their headers in the project settings"
        ),
        500.. => format!(
            "the ordinary request ended in an error inside the app (status {status}); the application log shows it. If it was a value in the request, add one that works under `samples` in the project settings"
        ),
        _ => format!(
            "the ordinary request was not accepted (status {status}). Add a request that works under `samples` in the project settings"
        ),
    }
}

impl Baseline {
    /// Why comparisons with the baseline would mean nothing.
    pub fn unusable(&self) -> Option<String> {
        (!self.ok).then(|| {
            format!(
                "the baseline request never succeeded (status {})",
                self.reply.status()
            )
        })
    }

    /// Why there is no input to test, when `inputs` is empty.
    pub fn no_input_reason(&self) -> &'static str {
        if self.excluded_credential_headers.is_empty() {
            "the endpoint has no input that analysis could find"
        } else {
            "the only input is the sign-in header"
        }
    }

    /// When an identity's own sign-in header was left out of `inputs`
    /// alongside other, genuinely fuzzable ones: a note so a check that
    /// still runs and passes does not read as having covered that header
    /// too, since it never tried it.
    pub fn credential_note(&self) -> Option<String> {
        if self.inputs.is_empty() || self.excluded_credential_headers.is_empty() {
            return None;
        }
        Some(format!(
            "not tested as an input: the sign-in header {}",
            self.excluded_credential_headers.join(", ")
        ))
    }
}

/// Finds an identity whose plain request works.
pub(crate) async fn establish(r: &mut Runner<'_>) -> Result<Baseline, Stop> {
    let endpoint = r.ctx.endpoint;
    let config = r.ctx.config;
    let order = match required_role(endpoint, r.ctx.endpoints, config) {
        Some((Role::Admin, _)) => [Role::Admin, Role::User, Role::Other, Role::Anonymous],
        _ => [Role::User, Role::Admin, Role::Other, Role::Anonymous],
    };
    let mut candidates: Vec<Option<&Identity>> = order
        .iter()
        .filter_map(|role| identity(config, *role))
        .map(Some)
        .collect();
    if !candidates
        .iter()
        .any(|c| c.is_some_and(|i| i.role == Role::Anonymous))
    {
        candidates.push(None);
    }
    let sample = config
        .samples
        .get(&endpoint.id)
        .cloned()
        .unwrap_or_default();
    // Never a fuzzable input for the generic checks: a header carrying this
    // identity's own credential (detected as a request-reading param when
    // the handler's own auth middleware reads it, `authorization` on
    // /admin/stats here) would have its real value overwritten by every
    // probe, breaking authentication for that request regardless of which
    // identity `base.identity` is -- every check iterating `base.inputs`
    // would then see nothing but refusals and end up "every test request
    // was refused" instead of a clean skip or a real
    // answer. auth.invalid-credentials already tests this channel on
    // purpose, with its own, deliberate tampering. Known gap: proofcell.json
    // has no way to mark which of an identity's headers actually carries
    // the credential, so every one of them is excluded here, not only
    // the sign-in one -- a second, non-credential header an identity sends
    // for some other reason would wrongly go untested too.
    let credential_names = credential_headers(config);
    let all_inputs = inputs(endpoint, &sample);
    let excluded_credential_headers: Vec<String> = all_inputs
        .iter()
        .filter(|input| {
            input.location == ParamLocation::Header
                && credential_names.contains(&input.name.to_ascii_lowercase())
        })
        .map(|input| input.name.clone())
        .collect();
    let inputs: Vec<Input> = all_inputs
        .iter()
        .filter(|input| {
            input.location != ParamLocation::Header
                || !credential_names.contains(&input.name.to_ascii_lowercase())
        })
        .cloned()
        .collect();

    r.begin(Meta {
        rule_id: "baseline",
        title: "Baseline request",
        suite: r.ctx.suites.first().copied().unwrap_or(Suite::Injection),
    });
    let mut chosen: Option<(Spec, Option<Role>, Reply)> = None;
    let mut ok = false;
    let mut result = Ok(());
    // The identities whose refusal other values might lift, and what has been sent.
    let mut retry = Vec::new();
    let mut sent = Vec::new();
    for who in candidates {
        let spec = spec_for(endpoint, config, who);
        let role = who.map(|i| i.role);
        let request = spec.build();
        sent.push((role, request.path.clone(), request.body.clone()));
        match r.send(role, request).await {
            Ok(reply) => {
                if about_the_values(&reply) {
                    retry.push(who);
                }
                let worked = (200..400).contains(&reply.status());
                if worked || chosen.is_none() {
                    chosen = Some((spec, role, reply));
                }
                if worked {
                    ok = true;
                    break;
                }
            }
            Err(stop) => {
                result = Err(stop);
                break;
            }
        }
    }
    let mut values = Values::new();
    let mut others = 0;
    let may_try = !is_sign_in(endpoint) && !values::asks_for_a_secret(&inputs);
    if !ok && result.is_ok() && may_try {
        'search: for other in values::variants(endpoint, config, &sample, &inputs) {
            for &who in &retry {
                if others == MAX_OTHER_REQUESTS {
                    break 'search;
                }
                let spec = spec_with_values(endpoint, config, who, &other);
                let role = who.map(|i| i.role);
                let request = spec.build();
                let key = (role, request.path.clone(), request.body.clone());
                if sent.contains(&key) {
                    continue;
                }
                sent.push(key);
                others += 1;
                match r.send(role, request).await {
                    Ok(reply) if (200..400).contains(&reply.status()) => {
                        let first = chosen.as_ref().map_or(0, |(_, _, reply)| reply.status());
                        let plain = spec_for(endpoint, config, who);
                        let changed: Vec<String> = inputs
                            .iter()
                            .filter(|i| other.contains_key(&i.key()))
                            .filter(|i| spec.value(i) != plain.value(i))
                            .map(|i| format!("`{}` = `{}`", i.name, spec.value(i)))
                            .collect();
                        r.note(format!(
                            "made-up values were refused (status {first}); the request was accepted with {}",
                            changed.join(", ")
                        ));
                        chosen = Some((spec, role, reply));
                        values = other;
                        ok = true;
                        break 'search;
                    }
                    Ok(_) => {}
                    Err(stop) => {
                        result = Err(stop);
                        break 'search;
                    }
                }
            }
        }
    }
    let mut stable = false;
    if result.is_ok()
        && let Some((spec, role, first)) = &chosen
        && first.response.is_some()
    {
        match r.send(*role, spec.build()).await {
            Ok(second) => {
                stable = second.status() == first.status()
                    && shape(second.body()) == shape(first.body());
            }
            Err(stop) => result = Err(stop),
        }
    }
    if !ok {
        let reply = chosen.as_ref().map(|(_, _, reply)| reply);
        let mut reason = refused(reply, config.identities.is_empty());
        if others > 0 {
            reason.push_str(&format!(
                ". Requests with other values were refused too ({others} tried)"
            ));
        }
        r.inconclusive(reason);
    }
    r.finish(result)?;
    r.refusal_is_answer = ok && is_sign_in(endpoint);
    let status = chosen.as_ref().map_or(0, |(_, _, reply)| reply.status());
    r.never_accepted = (!ok).then_some(status);
    r.inputs = inputs.iter().map(|i| (i.name.clone(), i.key())).collect();
    let (spec, identity, reply) = chosen.ok_or(Stop::Budget)?;
    Ok(Baseline {
        spec,
        identity,
        reply,
        inputs,
        excluded_credential_headers,
        values,
        ok,
        stable,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use pc_core::HttpRequest;

    fn baseline(inputs: Vec<Input>, excluded_credential_headers: Vec<String>) -> Baseline {
        Baseline {
            spec: Spec::default(),
            identity: None,
            reply: Reply {
                request: HttpRequest::default(),
                response: None,
                callbacks: Vec::new(),
                logs: Vec::new(),
            },
            inputs,
            excluded_credential_headers,
            values: Values::new(),
            ok: true,
            stable: true,
        }
    }

    #[test]
    fn a_header_the_app_reads_never_spoils_the_ordinary_request() {
        let param = |name: &str, location| pc_core::Param {
            name: name.into(),
            location,
            file: "server.js".into(),
            line: 1,
            examples: vec![],
            form: false,
        };
        let endpoint = Endpoint {
            id: "POST /login".into(),
            method: "POST".into(),
            path: "/login".into(),
            file: "server.js".into(),
            line: 1,
            handler: None,
            handler_file: None,
            handler_line: None,
            middlewares: vec![],
            params: vec![
                param("email", ParamLocation::Body),
                param("Content-Type", ParamLocation::Header),
                param("origin", ParamLocation::Header),
                param("x-shop", ParamLocation::Header),
            ],
        };
        let request = spec_for(&endpoint, &ProjectConfig::default(), None).build();
        assert_eq!(request.headers["content-type"], "application/json");
        assert_eq!(request.headers["x-shop"], "test");
        assert!(!request.headers.contains_key("origin"));
        let names: Vec<String> = inputs(&endpoint, &Sample::default())
            .into_iter()
            .map(|i| i.name)
            .collect();
        assert_eq!(names, ["email", "origin", "x-shop"]);
    }

    #[test]
    fn an_upload_is_sent_as_a_form_and_its_file_name_is_an_input() {
        let param = |name: &str, location| pc_core::Param {
            name: name.into(),
            location,
            file: "server.js".into(),
            line: 1,
            examples: vec![],
            form: false,
        };
        let endpoint = Endpoint {
            id: "POST /upload".into(),
            method: "POST".into(),
            path: "/upload".into(),
            file: "server.js".into(),
            line: 1,
            handler: None,
            handler_file: None,
            handler_line: None,
            middlewares: vec![],
            params: vec![
                param("photo", ParamLocation::File),
                param("title", ParamLocation::Body),
            ],
        };
        let mut config = ProjectConfig::default();
        let spec = spec_for(&endpoint, &config, None);
        let sent = spec.build();
        let boundary = sent.headers["content-type"]
            .strip_prefix("multipart/form-data; boundary=")
            .unwrap();
        let form = sent.body.unwrap();
        assert_eq!(form.matches(&format!("--{boundary}\r\n")).count(), 2);
        assert!(form.ends_with(&format!("\r\n--{boundary}--\r\n")));
        assert!(form.contains("name=\"title\"\r\n\r\ntest\r\n"));
        assert!(form.contains("name=\"photo\"; filename=\"test.txt\"\r\nContent-Type: text/plain"));

        // The name is what a check changes, and cannot break out of its place.
        let photo = Input {
            name: "photo".into(),
            location: ParamLocation::File,
        };
        assert_eq!(
            (spec.value(&photo), photo.key()),
            ("test.txt".into(), "file:photo".into())
        );
        let changed = spec.with(&photo, "a\"\r\nb.svg").build().body.unwrap();
        assert!(changed.contains("filename=\"a%22%0D%0Ab.svg\"\r\nContent-Type: image/svg+xml"));
        // Without the file it is still a form.
        let left_out = spec.without(&photo);
        assert!(left_out.is_form());
        assert!(!left_out.build().body.unwrap().contains("photo"));

        // A sample names the file among the fields.
        let body = serde_json::json!({ "photo": "cat.png", "title": "Cat" });
        let sample = Sample {
            body: Some(body),
            ..Sample::default()
        };
        let names: Vec<_> = inputs(&endpoint, &sample).iter().map(Input::key).collect();
        assert_eq!(names, ["file:photo", "body:title"]);
        config.samples.insert(endpoint.id.clone(), sample);
        let form = spec_for(&endpoint, &config, None).build().body.unwrap();
        assert!(form.contains("filename=\"cat.png\"\r\nContent-Type: image/png"));
        assert!(form.contains("name=\"title\"\r\n\r\nCat\r\n"));
        assert_eq!(form.matches("name=\"photo\"").count(), 1);
    }

    #[test]
    fn form_fields_are_sent_as_a_form_in_every_request() {
        let param = |name: &str, location, form| pc_core::Param {
            name: name.into(),
            location,
            file: "main.py".into(),
            line: 1,
            examples: vec![],
            form,
        };
        let mut endpoint = Endpoint {
            id: "POST /notes".into(),
            method: "POST".into(),
            path: "/notes".into(),
            file: "main.py".into(),
            line: 1,
            handler: None,
            handler_file: None,
            handler_line: None,
            middlewares: vec![],
            params: vec![
                param("title", ParamLocation::Body, true),
                param("body", ParamLocation::Body, true),
            ],
        };
        let config = ProjectConfig::default();
        let spec = spec_for(&endpoint, &config, None);
        let sent = spec.build();
        assert_eq!(
            sent.headers["content-type"],
            "application/x-www-form-urlencoded"
        );
        assert_eq!(sent.body.as_deref(), Some("body=test&title=test"));
        assert!(spec.is_form());

        // A probe is encoded like the rest, and cannot add a field of its own.
        let title = Input {
            name: "title".into(),
            location: ParamLocation::Body,
        };
        let probed = spec.with(&title, "a b&body=x'").build();
        assert_eq!(probed.headers, sent.headers);
        assert_eq!(
            probed.body.as_deref(),
            Some("body=test&title=a%20b%26body%3Dx%27")
        );
        assert_eq!(
            spec.without(&title).build().body.as_deref(),
            Some("body=test")
        );
        let body = Input {
            name: "body".into(),
            location: ParamLocation::Body,
        };
        let empty = spec.without(&title).without(&body).build();
        assert_eq!(empty.body.as_deref(), Some(""));
        assert_eq!(empty.headers, sent.headers);
        // A list is its values under one name.
        let listed = spec.with(&title, serde_json::json!(["a", "b"])).build();
        assert_eq!(listed.body.as_deref(), Some("body=test&title=a&title=b"));

        // With a file it is multipart.
        endpoint
            .params
            .push(param("doc", ParamLocation::File, true));
        let upload = spec_for(&endpoint, &config, None).build();
        assert!(upload.headers["content-type"].starts_with("multipart/form-data; boundary="));
        assert!(
            upload
                .body
                .unwrap()
                .contains("name=\"title\"\r\n\r\ntest\r\n")
        );

        // Without the mark a body is JSON, as before.
        endpoint.params = vec![param("title", ParamLocation::Body, false)];
        let json = spec_for(&endpoint, &config, None).build();
        assert_eq!(json.headers["content-type"], "application/json");
        assert_eq!(json.body.as_deref(), Some(r#"{"title":"test"}"#));
    }

    #[test]
    fn a_middleware_that_also_runs_on_the_login_guards_nothing() {
        let endpoint = |path: &str, middlewares: &[&str]| Endpoint {
            id: format!("GET {path}"),
            method: "GET".into(),
            path: path.into(),
            file: "server.js".into(),
            line: 1,
            handler: None,
            handler_file: None,
            handler_line: None,
            middlewares: middlewares.iter().map(|m| (*m).to_owned()).collect(),
            params: vec![],
        };
        let all = [
            endpoint("/search", &["session", "auth.attachUser"]),
            endpoint("/orders", &["session", "auth.attachUser", "auth.required"]),
            endpoint("/user/sign-in", &["session", "auth.attachUser"]),
        ];
        let config = ProjectConfig::default();
        let role = |i: usize| required_role(&all[i], &all, &config).map(|(role, _)| role);
        assert_eq!(role(0), None);
        assert_eq!(role(1), Some(Role::User));
        for loads in [
            "session",
            "passport.initialize",
            "passport.session",
            "csrfToken",
        ] {
            assert!(!is_auth_middleware(loads), "{loads}");
        }
        for checks in [
            "requireSession",
            "passport.authenticate",
            "verifyToken",
            "isAdmin",
        ] {
            assert!(is_auth_middleware(checks), "{checks}");
        }
    }

    #[test]
    fn a_refused_baseline_says_what_to_add() {
        let reply = |status, body: &str| Reply {
            request: HttpRequest::default(),
            response: Some(pc_core::HttpResponse {
                status,
                body: body.into(),
                ..Default::default()
            }),
            callbacks: Vec::new(),
            logs: Vec::new(),
        };
        assert!(refused(Some(&reply(401, "")), true).contains("`identities`"));
        assert!(refused(Some(&reply(403, "")), false).starts_with("every identity"));
        assert!(refused(Some(&reply(406, "")), true).contains("`samples`"));
        assert!(refused(None, true).contains("did not answer"));
        let missing = "Error: ENOENT: no such file or directory, open &#39;dist/en.json&#39;";
        let said = refused(Some(&reply(500, missing)), true);
        assert!(
            said.contains("`dist/en.json` is not in the sandbox"),
            "{said}"
        );
        assert!(refused(Some(&reply(500, "boom")), true).contains("application log"));
    }

    #[test]
    fn no_input_reason_names_the_sign_in_header_only_when_that_is_the_whole_cause() {
        let generic = baseline(Vec::new(), Vec::new());
        assert_eq!(
            generic.no_input_reason(),
            "the endpoint has no input that analysis could find"
        );

        let credential_only = baseline(Vec::new(), vec!["authorization".into()]);
        assert_eq!(
            credential_only.no_input_reason(),
            "the only input is the sign-in header"
        );
    }

    #[test]
    fn credential_note_is_silent_with_no_exclusion_or_no_input_left() {
        let no_exclusion = baseline(
            vec![Input {
                name: "q".into(),
                location: ParamLocation::Query,
            }],
            Vec::new(),
        );
        assert_eq!(no_exclusion.credential_note(), None);

        let nothing_left = baseline(Vec::new(), vec!["authorization".into()]);
        assert_eq!(
            nothing_left.credential_note(),
            None,
            "the empty-inputs case already gets its own distinct skip reason"
        );
    }

    #[test]
    fn credential_note_names_the_header_when_another_input_still_runs() {
        let mixed = baseline(
            vec![Input {
                name: "q".into(),
                location: ParamLocation::Query,
            }],
            vec!["authorization".into()],
        );
        let note = mixed.credential_note().expect("a note naming the header");
        assert!(note.contains("authorization"), "note was {note:?}");
    }
}
