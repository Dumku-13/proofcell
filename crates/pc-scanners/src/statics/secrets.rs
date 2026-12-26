//! Secrets written into the source: known token formats, and random-looking
//! values assigned to names that hold secrets. A value is never repeated in
//! full: every match on a line is masked before the line leaves this module,
//! and [`redact`] gives other modules the same treatment for one line of text.

use regex::Regex;
use std::sync::LazyLock;

pub(crate) struct Secret {
    pub rule: &'static str,
    pub what: &'static str,
    pub line: u32,
    /// The source line with every match on it masked, never the raw value.
    pub code: String,
    /// Name it was assigned to, or the token format. Stable across edits.
    pub name: String,
    pub high: bool,
}

fn rx(pattern: &str) -> Regex {
    // Constant patterns, all built by the tests.
    #[allow(clippy::unwrap_used)]
    Regex::new(pattern).unwrap()
}

/// A PEM header. The key material usually follows on later lines, but a
/// single-line service-account JSON embeds the whole thing with `\n`
/// escapes, so once this appears nothing else on the line is shown.
static PRIVATE_KEY: LazyLock<Regex> =
    LazyLock::new(|| rx(r"-----BEGIN (?:RSA |EC |OPENSSH |DSA |PGP )?PRIVATE KEY"));

/// Formats that identify themselves.
static KNOWN: LazyLock<Vec<(&'static str, Regex)>> = LazyLock::new(|| {
    vec![
        ("AWS access key", rx(r"\b(?:AKIA|ASIA)[0-9A-Z]{16}\b")),
        ("GitHub token", rx(r"\bgh[pousr]_[A-Za-z0-9]{36,}\b")),
        ("Stripe live key", rx(r"\b[sr]k_live_[0-9A-Za-z]{24,}\b")),
        ("Slack token", rx(r"\bxox[baprs]-[0-9A-Za-z-]{20,}\b")),
        ("Google API key", rx(r"\bAIza[0-9A-Za-z_-]{35}\b")),
        (
            "signed token (JWT)",
            rx(r"\beyJ[A-Za-z0-9_-]{8,}\.eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{16,}\b"),
        ),
        (
            "database password in a connection string",
            rx(
                r"\b(?:postgres(?:ql)?|mysql|mongodb(?:\+srv)?|rediss?|amqps?)://[^\s:/@'\x22`$]+:([^\s:/@'\x22`$]{4,})@",
            ),
        ),
    ]
});

static ASSIGNMENT: LazyLock<Regex> = LazyLock::new(|| {
    rx(
        r#"(?i)["']?\b([A-Za-z0-9_.-]*(?:secret|passwd|password|api_?key|apikey|access_?key|auth_?token|private_?key|client_?secret|token)[A-Za-z0-9_-]*)["']?\s*[:=]\s*["'`]([^"'`\s]{8,})["'`]"#,
    )
});

const PLACEHOLDERS: [&str; 12] = [
    "changeme",
    "change_me",
    "change-me",
    "example",
    "placeholder",
    "your_",
    "your-",
    "dummy",
    "xxxx",
    "****",
    "<",
    "${",
];

/// Bits of entropy per character.
fn entropy(text: &str) -> f64 {
    let mut counts = std::collections::HashMap::new();
    for c in text.chars() {
        *counts.entry(c).or_insert(0u32) += 1;
    }
    let total = text.chars().count() as f64;
    counts
        .values()
        .map(|&n| {
            let p = f64::from(n) / total;
            -p * p.log2()
        })
        .sum()
}

fn placeholder(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    PLACEHOLDERS.iter().any(|p| lower.contains(p))
}

/// Words, paths and route names are not secrets however they are labelled.
fn looks_random(value: &str) -> bool {
    let classes = [
        value.chars().any(|c| c.is_ascii_lowercase()),
        value.chars().any(|c| c.is_ascii_uppercase()),
        value.chars().any(|c| c.is_ascii_digit()),
        value.chars().any(|c| !c.is_ascii_alphanumeric()),
    ];
    let mixed = classes.iter().filter(|c| **c).count();
    !value.starts_with('/')
        && !value.contains("://")
        && entropy(value) >= 3.0
        && (mixed >= 3 || (mixed == 2 && classes[2] && value.len() >= 16))
}

/// Keeps a hint of the value (enough to tell two different secrets apart)
/// without exposing it.
pub(crate) fn mask(value: &str) -> String {
    let chars: Vec<char> = value.chars().collect();
    let keep = |from: &[char]| from.iter().collect::<String>();
    if chars.len() <= 10 {
        return format!("{}…", keep(&chars[..2.min(chars.len())]));
    }
    format!("{}…{}", keep(&chars[..4]), keep(&chars[chars.len() - 2..]))
}

/// Byte spans of `line` that are a secret value, each annotated. Sorted and
/// stripped of overlaps so a redaction pass can apply them in order.
struct Span {
    start: usize,
    end: usize,
    what: &'static str,
    name: String,
    rule: &'static str,
    high: bool,
}

fn spans(line: &str) -> Vec<Span> {
    let mut hits: Vec<Span> = Vec::new();
    for (what, pattern) in KNOWN.iter() {
        for found in pattern.find_iter(line) {
            if placeholder(found.as_str()) {
                continue;
            }
            hits.push(Span {
                start: found.start(),
                end: found.end(),
                what,
                name: (*what).to_owned(),
                rule: "static.secret.token",
                high: true,
            });
        }
    }
    for captures in ASSIGNMENT.captures_iter(line) {
        let (Some(name), Some(value)) = (captures.get(1), captures.get(2)) else {
            continue;
        };
        if placeholder(value.as_str()) || !looks_random(value.as_str()) {
            continue;
        }
        hits.push(Span {
            start: value.start(),
            end: value.end(),
            what: "hard-coded credential",
            name: name.as_str().to_owned(),
            rule: "static.secret.assignment",
            high: false,
        });
    }
    hits.sort_by_key(|h| h.start);
    // A token format and the assignment pattern can both match the same
    // value; keep the first (tokens are listed first) and drop what overlaps.
    let mut kept: Vec<Span> = Vec::new();
    for hit in hits {
        if kept.last().is_some_and(|last: &Span| hit.start < last.end) {
            continue;
        }
        kept.push(hit);
    }
    kept
}

/// Masks every span in `line`, never showing the raw text in between twice.
fn apply(line: &str, spans: &[Span]) -> String {
    let mut out = String::new();
    let mut pos = 0;
    for span in spans {
        out.push_str(&line[pos..span.start]);
        out.push_str(&mask(&line[span.start..span.end]));
        pos = span.end;
    }
    out.push_str(&line[pos..]);
    out.trim().to_owned()
}

/// Masks whatever this module would flag as a secret in one line of text,
/// for evidence built elsewhere (a trace step, a note) that may quote source.
/// Safe to call on already-masked text.
pub(crate) fn redact_line(line: &str) -> String {
    if PRIVATE_KEY.is_match(line) {
        return "-----BEGIN PRIVATE KEY----- [redacted]".into();
    }
    let found = spans(line);
    if found.is_empty() {
        line.to_owned()
    } else {
        apply(line, &found)
    }
}

/// [`redact_line`] applied to every line of a longer, possibly multi-line text.
pub(crate) fn redact(text: &str) -> String {
    text.lines().map(redact_line).collect::<Vec<_>>().join("\n")
}

/// Masks one known literal value wherever it appears in `line`. For a secret
/// whose value is known from the syntax tree rather than matched by pattern,
/// such as a literal passed to `jwt.sign`.
pub(crate) fn mask_literal(line: &str, value: &str) -> String {
    if value.len() < 4 {
        return redact_line(line);
    }
    redact_line(&line.replacen(value, &mask(value), 1))
}

pub(crate) fn scan(text: &str) -> Vec<Secret> {
    let mut out = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if line.len() > 4000 {
            continue;
        }
        let number = index as u32 + 1;
        if PRIVATE_KEY.is_match(line) {
            out.push(Secret {
                rule: "static.secret.token",
                what: "private key",
                line: number,
                code: "-----BEGIN PRIVATE KEY----- [redacted]".into(),
                name: "private key".into(),
                high: true,
            });
            continue;
        }
        let found = spans(line);
        if found.is_empty() {
            continue;
        }
        let masked = apply(line, &found);
        for span in &found {
            out.push(Secret {
                rule: span.rule,
                what: span.what,
                line: number,
                code: masked.clone(),
                name: span.name.clone(),
                high: span.high,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    // Made-up keys are put together from pieces, so that nothing takes this file for a leak.

    #[test]
    fn finds_formats_and_masks_the_value() {
        let found = scan(concat!(
            "const k = 'sk_",
            "live_51FixtureOnlyNotARealKey9Qx7';"
        ));
        assert_eq!(found.len(), 1);
        assert!(!found[0].code.contains("FixtureOnly"));
        assert_eq!(found[0].what, "Stripe live key");
    }

    #[test]
    fn finds_random_looking_credentials() {
        assert_eq!(scan("const apiKey = 'q7Zp2mW9xL4vB1nR';").len(), 1);
        assert_eq!(scan("  client_secret: \"Hx9#kd0Qm2pLz\",").len(), 1);
    }

    #[test]
    fn ignores_placeholders_words_and_environment_reads() {
        for line in [
            "const password = 'changeme123';",
            "const apiKey = 'your_api_key_here';",
            "const secret = process.env.SECRET;",
            "const tokenPath = '/var/run/token';",
            "const passwordField = 'password';",
            "const token = `${prefix}-token`;",
            "const KEY = 'AKIAIOSFODNN7EXAMPLE';",
            "const url = 'postgres://app:${PASSWORD}@db/app';",
        ] {
            assert!(scan(line).is_empty(), "{line}");
        }
    }

    #[test]
    fn masks_every_secret_on_one_line() {
        let found = scan(concat!(
            "const k='AKIA",
            "IOSFODNN7LIVEKEY', s=\"sk_",
            "live_51FixtureOnlyNotARealKey9Qx7\";"
        ));
        assert_eq!(found.len(), 2);
        for secret in &found {
            assert!(!secret.code.contains("FODNN7LIVEKEY"));
            assert!(!secret.code.contains("FixtureOnlyNotARealKey9Qx7"));
        }
    }

    #[test]
    fn redacts_a_single_line_pem_key_entirely() {
        let line = r#"{"private_key": "-----BEGIN PRIVATE KEY-----\nMIIEvQIBADANBgkqhkiG9w0BA\n-----END PRIVATE KEY-----\n"}"#;
        let found = scan(line);
        assert_eq!(found.len(), 1);
        assert!(!found[0].code.contains("MIIEvQIBADANBgkqhkiG9w0BA"));
        assert_eq!(redact_line(line), "-----BEGIN PRIVATE KEY----- [redacted]");
    }

    #[test]
    fn redact_handles_plain_text_and_multiple_lines() {
        assert_eq!(redact_line("fix: rotate the key"), "fix: rotate the key");
        let text = "line one\nconst apiKey = 'q7Zp2mW9xL4vB1nR';\nline three";
        let out = redact(text);
        assert!(!out.contains("q7Zp2mW9xL4vB1nR"));
        assert_eq!(out.lines().count(), 3);
    }

    #[test]
    fn mask_literal_hides_a_value_matched_by_the_syntax_tree_not_a_pattern() {
        let masked = mask_literal(
            r#"jwt.sign(claims, "s3cr3t-signing-key")"#,
            "s3cr3t-signing-key",
        );
        assert!(!masked.contains("s3cr3t-signing-key"));
        assert!(masked.contains("jwt.sign"));
    }
}
