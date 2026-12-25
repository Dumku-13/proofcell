//! Settings that weaken the application: TLS, cookies, CORS, hashing, random
//! tokens, JWT handling and missing security headers.

use super::taint::{first_named, is_function};
use pc_core::Severity;
use pc_js::{SourceFile, string_value, walk};
use tree_sitter::Node;

pub(crate) struct Weakness {
    pub rule: &'static str,
    pub title: &'static str,
    pub cwe: &'static str,
    pub severity: Severity,
    pub line: u32,
    pub detail: String,
    pub fix: &'static str,
}

fn args(node: Node<'_>) -> Vec<Node<'_>> {
    node.child_by_field_name("arguments")
        .map(|a| {
            a.named_children(&mut a.walk())
                .filter(|c| c.kind() != "comment")
                .collect()
        })
        .unwrap_or_default()
}

fn key_name(file: &SourceFile, node: Node<'_>) -> String {
    file.text(node).trim_matches(['"', '\'']).to_owned()
}

/// The value of `name` in an object literal.
fn property<'t>(file: &SourceFile, object: Node<'t>, name: &str) -> Option<Node<'t>> {
    object
        .named_children(&mut object.walk())
        .find(|p| {
            p.kind() == "pair"
                && p.child_by_field_name("key")
                    .is_some_and(|k| key_name(file, k) == name)
        })
        .and_then(|p| p.child_by_field_name("value"))
}

/// The declared or assigned names around a node, nearest first.
fn owners(file: &SourceFile, node: Node<'_>) -> Vec<String> {
    let mut names = Vec::new();
    let mut current = node;
    while let Some(parent) = current.parent() {
        let name = match parent.kind() {
            "variable_declarator" => parent.child_by_field_name("name"),
            "assignment_expression" => parent.child_by_field_name("left"),
            "pair" => parent.child_by_field_name("key"),
            "function_declaration" | "method_definition" => parent.child_by_field_name("name"),
            _ => None,
        };
        if let Some(name) = name {
            names.push(file.text(name).to_owned());
        }
        if is_function(parent) && names.is_empty() {
            // An inline callback: keep looking for what it is assigned to.
        } else if matches!(parent.kind(), "statement_block" | "program") && !names.is_empty() {
            break;
        }
        current = parent;
    }
    names
}

fn mentions(names: &[String], words: &[&str]) -> bool {
    names.iter().any(|n| {
        let n = n.to_ascii_lowercase();
        words.iter().any(|w| n.contains(w))
    })
}

const SECRET_WORDS: [&str; 8] = [
    "token",
    "secret",
    "password",
    "apikey",
    "api_key",
    "sessionid",
    "otp",
    "nonce",
];

pub(crate) const UPLOAD_NAME: &str = "static.upload-client-name";

/// The callback of multer's `filename` option passing on `file.originalname` as it is.
fn keeps_client_name(file: &SourceFile, call: Node<'_>) -> bool {
    if call.kind() != "call_expression" {
        return false;
    }
    let mut at = call;
    let function = loop {
        match at.parent() {
            Some(parent) if is_function(parent) => break parent,
            Some(parent) => at = parent,
            None => return false,
        }
    };
    let name = if function.kind() == "method_definition" {
        function.child_by_field_name("name")
    } else {
        let pair = function.parent().filter(|p| p.kind() == "pair");
        pair.and_then(|p| p.child_by_field_name("key"))
    };
    if name.is_none_or(|n| key_name(file, n) != "filename") {
        return false;
    }
    let Some(parameters) = function.child_by_field_name("parameters") else {
        return false;
    };
    // TypeScript wraps each in a `required_parameter`.
    let of = |at: u32| {
        let parameter = parameters.named_child(at)?;
        let pattern = parameter.child_by_field_name("pattern");
        Some(file.text(pattern.unwrap_or(parameter)))
    };
    let (Some(upload), Some(done)) = (of(1), of(2)) else {
        return false;
    };
    let callee = call.child_by_field_name("function").map(|c| file.text(c));
    let given = call
        .child_by_field_name("arguments")
        .and_then(|a| a.named_child(1))
        .map(|a| file.text(a));
    callee == Some(done) && given == Some(&format!("{upload}.originalname"))
}

pub(crate) const JWT_NOT_VERIFIED: &str = "static.jwt-not-verified";

pub(crate) fn scan(file: &SourceFile) -> Vec<Weakness> {
    let mut out = Vec::new();
    let mut origin_any = None;
    let mut credentials_header = false;
    walk(file.root(), &mut |node| {
        let line = file.line(node);
        // `line_text` scans from the start of the file every call, so for a
        // large file calling it for every node visited (not just the rare
        // one that turns into a finding) turned a tree walk quadratic in
        // file size. Computed only where actually needed below instead.
        let mut add = |rule, title, cwe, severity, fix, literal: Option<&str>| {
            let code = file.line_text(line).to_owned();
            let detail = match literal {
                // Never show a secret literal the syntax tree gave us, even
                // when the generic patterns in `secrets` would not catch it.
                Some(value) => super::secrets::mask_literal(&code, value),
                None => code,
            };
            out.push(Weakness {
                rule,
                title,
                cwe,
                severity,
                line,
                detail,
                fix,
            });
        };
        if keeps_client_name(file, node) {
            add(
                UPLOAD_NAME,
                "Uploaded files keep the name the client gave them",
                "CWE-434",
                Severity::Medium,
                "Store the file under a name of your own, such as `crypto.randomUUID()`, with an ending from an allow-list. A name from the client can replace another file, or make the server hand it out as a page.",
                None,
            );
        }
        match node.kind() {
            "pair" => {
                let key = node
                    .child_by_field_name("key")
                    .map(|k| key_name(file, k))
                    .unwrap_or_default();
                let value = node
                    .child_by_field_name("value")
                    .map(|v| file.text(v))
                    .unwrap_or_default();
                if key == "rejectUnauthorized" && value == "false" {
                    add(
                        "static.tls-verification-disabled",
                        "TLS certificate verification is turned off",
                        "CWE-295",
                        Severity::High,
                        "Remove `rejectUnauthorized: false`. For a private certificate authority, pass it in `ca` instead.",
                        None,
                    );
                }
            }
            "assignment_expression" => {
                let left = node
                    .child_by_field_name("left")
                    .map(|n| file.text(n))
                    .unwrap_or_default();
                let right = node
                    .child_by_field_name("right")
                    .map(|n| file.text(n).trim_matches(['"', '\'']))
                    .unwrap_or_default();
                if left.ends_with("NODE_TLS_REJECT_UNAUTHORIZED") && right == "0" {
                    add(
                        "static.tls-verification-disabled",
                        "TLS certificate verification is turned off",
                        "CWE-295",
                        Severity::High,
                        "Delete this line. For a private certificate authority, set NODE_EXTRA_CA_CERTS.",
                        None,
                    );
                }
            }
            "call_expression" | "new_expression" => {
                let callee = node
                    .child_by_field_name("function")
                    .or_else(|| node.child_by_field_name("constructor"));
                let Some(callee) = callee else { return };
                let name = callee
                    .child_by_field_name("property")
                    .map_or_else(|| file.text(callee), |p| file.text(p));
                let object = callee
                    .child_by_field_name("object")
                    .map(|o| file.text(o))
                    .unwrap_or_default();
                let arguments = args(node);
                let first = arguments.first().and_then(|a| string_value(file, *a));
                match name {
                    "createHash" => {
                        let algorithm = first.clone().unwrap_or_default().to_ascii_lowercase();
                        let weak = matches!(
                            algorithm.as_str(),
                            "md4" | "md5" | "sha1" | "sha256" | "sha512"
                        );
                        // Look at what is hashed, not only the name of the result.
                        let mut hashed = owners(file, node);
                        let mut outer = node;
                        while let Some(parent) = outer.parent() {
                            if matches!(
                                parent.kind(),
                                "member_expression" | "call_expression" | "arguments"
                            ) {
                                outer = parent;
                            } else {
                                break;
                            }
                        }
                        hashed.push(file.text(outer).to_owned());
                        if weak && mentions(&hashed, &["password", "passwd", "pwd"]) {
                            add(
                                "static.weak-password-hash",
                                "Passwords are hashed with a fast algorithm",
                                "CWE-916",
                                Severity::High,
                                "Hash passwords with scrypt, bcrypt or Argon2 and a salt per password.",
                                None,
                            );
                        }
                    }
                    "random" if object == "Math" => {
                        if mentions(&owners(file, node), &SECRET_WORDS) {
                            add(
                                "static.insecure-random",
                                "A secret value comes from Math.random",
                                "CWE-338",
                                Severity::Medium,
                                "Use `crypto.randomBytes` or `crypto.randomUUID`.",
                                None,
                            );
                        }
                    }
                    "cookie" if arguments.len() >= 2 => {
                        let cookie = first.unwrap_or_default().to_ascii_lowercase();
                        let sensitive = ["session", "token", "auth", "sid", "jwt", "remember"]
                            .iter()
                            .any(|w| cookie.contains(w));
                        let options = arguments.get(2).copied();
                        // Options held in a variable cannot be judged here.
                        if sensitive && options.is_none_or(|o| o.kind() == "object") {
                            let on = |key: &str| {
                                options
                                    .and_then(|o| property(file, o, key))
                                    .is_some_and(|v| file.text(v) != "false")
                            };
                            if !on("httpOnly") || !on("secure") {
                                add(
                                    "static.insecure-cookie",
                                    "A sign-in cookie is readable by scripts or sent over plain HTTP",
                                    "CWE-1004",
                                    Severity::Medium,
                                    "Set `httpOnly: true`, `secure: true` and `sameSite: 'lax'` or stricter.",
                                    None,
                                );
                            }
                        }
                    }
                    "cors" if object.is_empty() => {
                        if let Some(options) = arguments.first().filter(|o| o.kind() == "object") {
                            let origin = property(file, *options, "origin").map(|v| file.text(v));
                            let credentials = property(file, *options, "credentials")
                                .is_some_and(|v| file.text(v) == "true");
                            if credentials && matches!(origin, Some("'*'" | "\"*\"" | "true")) {
                                add(
                                    "static.cors-credentials",
                                    "CORS lets any website send credentialed requests",
                                    "CWE-942",
                                    Severity::High,
                                    "List the origins you trust instead of allowing all of them with credentials.",
                                    None,
                                );
                            }
                        }
                    }
                    "setHeader" | "set" | "header" => {
                        let header = first.unwrap_or_default().to_ascii_lowercase();
                        let value = arguments.get(1).map(|v| file.text(*v)).unwrap_or_default();
                        if header == "access-control-allow-origin"
                            && (value.trim_matches(['"', '\'']) == "*"
                                || value.contains("headers.origin"))
                        {
                            origin_any = Some((line, file.line_text(line).to_owned()));
                        }
                        if header == "access-control-allow-credentials" && value.contains("true") {
                            credentials_header = true;
                        }
                    }
                    "sign" | "verify" | "decode"
                        if object.to_ascii_lowercase().contains("jwt")
                            || object == "jsonwebtoken" =>
                    {
                        let secret = arguments.get(1);
                        let literal = secret.and_then(|s| string_value(file, *s));
                        if name != "decode"
                            && let Some(literal) = &literal
                        {
                            add(
                                "static.jwt-literal-secret",
                                "A JWT secret is written in the source",
                                "CWE-798",
                                Severity::High,
                                "Read the signing key from the environment and rotate the one in the code.",
                                Some(literal),
                            );
                        }
                        if name == "decode" && !checked_elsewhere(file, node, &arguments) {
                            add(
                                JWT_NOT_VERIFIED,
                                "A JWT is read without checking its signature",
                                "CWE-347",
                                Severity::High,
                                "Use `jwt.verify` with a fixed `algorithms` list.",
                                None,
                            );
                        }
                        let none = arguments.iter().any(|a| {
                            a.kind() == "object"
                                && property(file, *a, "algorithms")
                                    .is_some_and(|v| file.text(v).contains("none"))
                        });
                        if none {
                            add(
                                JWT_NOT_VERIFIED,
                                "A JWT is accepted with no signature",
                                "CWE-347",
                                Severity::Critical,
                                "Remove `none` from `algorithms`.",
                                None,
                            );
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    });
    if let Some((line, detail)) = origin_any
        && credentials_header
    {
        out.push(Weakness {
            rule: "static.cors-credentials",
            title: "CORS lets any website send credentialed requests",
            cwe: "CWE-942",
            severity: Severity::High,
            line,
            detail,
            fix: "List the origins you trust instead of allowing all of them with credentials.",
        });
    }
    out.extend(manual_jwt(file));
    out
}

/// Whether the token that `jwt.decode` reads is also verified: by a function around the
/// call, or, where only its header is wanted to choose the key (`complete: true`), by the
/// same file. A `verify` that only some other route calls says nothing about this one.
fn checked_elsewhere(file: &SourceFile, decode: Node<'_>, arguments: &[Node<'_>]) -> bool {
    let verifies = |text: &str| text.contains(".verify(");
    let for_the_header = arguments.iter().any(|a| {
        a.kind() == "object"
            && property(file, *a, "complete").is_some_and(|v| file.text(v) == "true")
    });
    let mut around = std::iter::successors(decode.parent(), Node::parent);
    let mut in_a_function = false;
    let checked = around.any(|node| {
        let function = is_function(node);
        in_a_function |= function;
        function && verifies(file.text(node))
    });
    checked || ((for_the_header || !in_a_function) && verifies(&file.source))
}

/// A token's payload decoded by hand in a file that never checks a signature.
fn manual_jwt(file: &SourceFile) -> Option<Weakness> {
    let source = &file.source;
    let checks = ["createHmac", "createVerify", ".verify(", "timingSafeEqual"]
        .iter()
        .any(|c| source.contains(c));
    if checks {
        return None;
    }
    let mut found = None;
    walk(file.root(), &mut |node| {
        if found.is_some() || node.kind() != "call_expression" {
            return;
        }
        let text = file.text(node);
        let split_token = text.starts_with("JSON.parse(")
            && text.contains("Buffer.from(")
            && text.contains("base64")
            && (text.contains("split(\".\")")
                || text.contains("split('.')")
                || first_named(node).is_some() && mentions_token(text));
        if split_token {
            let line = file.line(node);
            found = Some(Weakness {
                rule: JWT_NOT_VERIFIED,
                title: "A JWT is read without checking its signature",
                cwe: "CWE-347",
                severity: Severity::High,
                line,
                detail: file.line_text(line).to_owned(),
                fix: "Verify the signature, with a fixed algorithm, before trusting any claim.",
            });
        }
    });
    found
}

fn mentions_token(text: &str) -> bool {
    let t = text.to_ascii_lowercase();
    t.contains("token") || t.contains("jwt") || t.contains("payload")
}

/// An Express app that sends no security headers. Returns the line creating it.
pub(crate) fn missing_headers(files: &[SourceFile]) -> Option<(usize, u32)> {
    let hardened = files.iter().any(|f| {
        let s = f.source.to_ascii_lowercase();
        s.contains("helmet")
            || s.contains("content-security-policy")
            || s.contains("x-content-type-options")
    });
    if hardened {
        return None;
    }
    files.iter().enumerate().find_map(|(index, file)| {
        let mut line = None;
        walk(file.root(), &mut |node| {
            if line.is_none()
                && node.kind() == "call_expression"
                && node
                    .child_by_field_name("function")
                    .is_some_and(|f| file.text(f) == "express")
            {
                line = Some(file.line(node));
            }
        });
        line.map(|l| (index, l))
    })
}
