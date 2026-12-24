//! What must not be shown: names that stand for a secret, and the values written under them.
//! When in doubt, something counts as secret.

use crate::interp::{field, named, unwrap_expr};
use pc_js::SourceFile;
use regex::Regex;
use std::collections::HashSet;
use std::sync::LazyLock;
use tree_sitter::Node;

/// A longer expression is not a name.
const MAX_NAME: usize = 200;
/// Values kept of one declaration, and how deep it is read.
const MAX_VALUES: usize = 1_000;
const DEPTH: u32 = 8;

/// `resetToken`, `API_KEYS` and `x-auth` name a secret; `sortKey` and `countryCode` do not.
pub(crate) fn is_secret_name(name: &str) -> bool {
    static WORD: LazyLock<Regex> =
        LazyLock::new(|| Regex::new("[A-Z]+[a-z0-9]*|[a-z0-9]+").expect("a valid pattern"));
    if name.len() > MAX_NAME {
        return true;
    }
    let letters = name.chars().filter(char::is_ascii_alphanumeric);
    let all: String = letters.map(|c| c.to_ascii_lowercase()).collect();
    let anywhere = [
        "password",
        "passwd",
        "passphrase",
        "passcode",
        "pincode",
        "secret",
        "token",
        "apikey",
        "accesskey",
        "authkey",
        "privatekey",
        "credential",
        "sessionid",
    ];
    if anywhere.iter().any(|w| all.contains(w)) {
        return true;
    }
    let words: Vec<String> = WORD
        .find_iter(name)
        .map(|w| w.as_str().to_lowercase())
        .collect();
    // `sortKey` and `sortkey`: the word in front says what it is.
    let kind = |word: &str, ending: &str, harmless: &[&str]| {
        word.strip_suffix(ending).is_some_and(|front| {
            !harmless.contains(&front) && !words.iter().any(|w| harmless.contains(&w.as_str()))
        })
    };
    let is_secret = |word: &str| {
        matches!(
            word,
            "pass"
                | "pwd"
                | "pw"
                | "otp"
                | "pin"
                | "totp"
                | "mfa"
                | "cred"
                | "auth"
                | "oauth"
                | "authorization"
                | "bearer"
                | "session"
                | "sess"
                | "sid"
                | "cookie"
                | "jwt"
                | "csrf"
                | "xsrf"
                | "signature"
                | "sig"
                | "hmac"
                | "nonce"
                | "hash"
                | "salt"
                | "captcha"
                | "answer"
                | "cvv"
                | "cvc"
                | "ssn"
        ) || kind(
            word,
            "key",
            &[
                "sort", "order", "group", "field", "primary", "foreign", "hot", "mon", "tur",
                "don", "whis", "joc", "hoc",
            ],
        ) || kind(
            word,
            "code",
            &[
                "country", "currency", "language", "lang", "status", "error", "postal", "post",
                "zip", "area", "region", "locale", "bar", "qr", "geo", "uni", "en", "de", "op",
            ],
        )
    };
    words.iter().any(|word| {
        let one = |ending| word.strip_suffix(ending).is_some_and(is_secret);
        is_secret(word) || one("s") || one("es")
    })
}

/// Every value that the source writes under the name of a secret. It is not to be shown
/// wherever else it turns up, because a value goes by many names on its way.
pub(crate) fn secret_values(files: &[SourceFile]) -> HashSet<String> {
    let mut values = HashSet::new();
    for file in files {
        pc_js::walk(file.root(), &mut |node| {
            let (name, value) = match node.kind() {
                "variable_declarator" => ("name", "value"),
                "pair" => ("key", "value"),
                "assignment_expression" | "assignment_pattern" | "object_assignment_pattern" => {
                    ("left", "right")
                }
                "public_field_definition" => ("name", "value"),
                "field_definition" => ("property", "value"),
                "enum_declaration" => ("name", "body"),
                _ => return,
            };
            let (Some(name), Some(value)) = (field(node, name), field(node, value)) else {
                return;
            };
            let name = file.text(name).trim_matches(['"', '\'']);
            // `{ key: 'name', .. }` is most often a column or a field.
            let weak = node.kind() == "pair" && matches!(name, "key" | "code" | "hash" | "answer");
            if !weak && !matches!(name.len(), 0 | MAX_NAME..) && is_secret_name(name) {
                gather(file, value, &mut values, &mut 0, DEPTH);
            }
        });
    }
    values
}

fn gather(
    file: &SourceFile,
    node: Node<'_>,
    values: &mut HashSet<String>,
    count: &mut usize,
    depth: u32,
) {
    let Some(depth) = depth.checked_sub(1) else {
        return;
    };
    *count += 1;
    if *count > MAX_VALUES {
        return;
    }
    let node = unwrap_expr(node);
    let mut within = |nodes: Vec<Node<'_>>| {
        for node in nodes.into_iter().take(MAX_VALUES) {
            gather(file, node, values, count, depth);
        }
    };
    match node.kind() {
        "string" | "template_string" => values.extend(pc_js::string_value(file, node)),
        "property_identifier" => {
            values.insert(file.text(node).to_owned());
        }
        // One of a few digits is no secret, and likely to be something else as well.
        "number" if file.text(node).len() >= 4 => {
            values.insert(file.text(node).replace('_', ""));
        }
        "array" | "object" | "enum_body" => within(named(node)),
        "pair" | "enum_assignment" => {
            let parts = ["key", "value"].iter().filter_map(|part| field(node, part));
            within(parts.collect());
        }
        "new_expression" => within(field(node, "arguments").map(named).unwrap_or_default()),
        "call_expression" => {
            let callee = field(node, "function").map_or("", |c| file.text(c));
            if callee == "Object.freeze" {
                within(field(node, "arguments").map(named).unwrap_or_default());
            }
        }
        "binary_expression" => {
            let sides = ["left", "right"]
                .iter()
                .filter_map(|side| field(node, side));
            within(sides.collect());
        }
        "ternary_expression" => {
            let sides = ["consequence", "alternative"];
            within(sides.iter().filter_map(|side| field(node, side)).collect());
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_are_told_by_their_name() {
        for name in [
            "password",
            "resetToken",
            "x-api-key",
            "x-api-keys",
            "key",
            "API_KEYS",
            "VALID_KEYS",
            "otpCode",
            "code",
            "codes",
            "userPass",
            "pw",
            "passcode",
            "pincode",
            "pins",
            "sessionid",
            "session_id",
            "accesskey",
            "signingkey",
            "authkey",
            "hashes",
            "config.auth.user",
        ] {
            assert!(is_secret_name(name), "{name}");
        }
        for name in [
            "sortKey",
            "sortkey",
            "sort_keys",
            "countryCode",
            "zipcode",
            "statusCodes",
            "passenger",
            "keyword",
            "pinned",
            "author",
            "authors",
            "monkey",
            "encode",
            "id",
            "address",
        ] {
            assert!(!is_secret_name(name), "{name}");
        }
    }

    #[test]
    fn values_are_found_under_secret_names() {
        let source =
            "const TOKEN = process.env.T || 'a1'; const x = { password: 'b2', key: 'name' };
            const API_KEYS = ['c3', { id: 'd4' }]; const tokens = { e5: 'f6' }; user.pin = 123456;
            const secrets = new Set(['g7']); class A { static secret = 'h8' } const plain = 'i9';
            const token = sign({ role: 'admin' }); const pins = { a: 1 };";
        let file = pc_js::parse("a.js", source.to_owned()).unwrap();
        let mut found: Vec<String> = secret_values(&[file]).into_iter().collect();
        found.sort();
        let expected = [
            "123456", "a", "a1", "b2", "c3", "d4", "e5", "f6", "g7", "h8", "id",
        ];
        assert_eq!(found, expected);
    }
}
