//! Secrets written into the source: known token formats, and random-looking
//! values assigned to names that hold secrets. The value is never repeated in
//! full.

use regex::Regex;
use std::sync::LazyLock;

pub(crate) struct Secret {
    pub rule: &'static str,
    pub what: &'static str,
    pub line: u32,
    /// The source line with the value masked.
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

/// Formats that identify themselves.
static KNOWN: LazyLock<Vec<(&'static str, Regex)>> = LazyLock::new(|| {
    vec![
        ("AWS access key", rx(r"\b(?:AKIA|ASIA)[0-9A-Z]{16}\b")),
        ("GitHub token", rx(r"\bgh[pousr]_[A-Za-z0-9]{36,}\b")),
        ("Stripe live key", rx(r"\b[sr]k_live_[0-9A-Za-z]{24,}\b")),
        ("Slack token", rx(r"\bxox[baprs]-[0-9A-Za-z-]{20,}\b")),
        ("Google API key", rx(r"\bAIza[0-9A-Za-z_-]{35}\b")),
        (
            "private key",
            rx(r"-----BEGIN (?:RSA |EC |OPENSSH |DSA |PGP )?PRIVATE KEY"),
        ),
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

fn mask(value: &str) -> String {
    let chars: Vec<char> = value.chars().collect();
    let keep = |from: &[char]| from.iter().collect::<String>();
    if chars.len() <= 10 {
        return format!("{}…", keep(&chars[..2.min(chars.len())]));
    }
    format!("{}…{}", keep(&chars[..4]), keep(&chars[chars.len() - 2..]))
}

pub(crate) fn scan(text: &str) -> Vec<Secret> {
    let mut out = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if line.len() > 4000 {
            continue;
        }
        let number = index as u32 + 1;
        let mut found = false;
        for (what, pattern) in KNOWN.iter() {
            let Some(captures) = pattern.captures(line) else {
                continue;
            };
            let Some(hit) = captures.get(1).or_else(|| captures.get(0)) else {
                continue;
            };
            if placeholder(captures.get(0).map_or("", |m| m.as_str())) {
                continue;
            }
            out.push(Secret {
                rule: "static.secret.token",
                what,
                line: number,
                code: line
                    .replace(hit.as_str(), &mask(hit.as_str()))
                    .trim()
                    .to_owned(),
                name: (*what).to_owned(),
                high: true,
            });
            found = true;
            break;
        }
        if found {
            continue;
        }
        if let Some(captures) = ASSIGNMENT.captures(line)
            && let (Some(name), Some(value)) = (captures.get(1), captures.get(2))
            && !placeholder(value.as_str())
            && looks_random(value.as_str())
        {
            out.push(Secret {
                rule: "static.secret.assignment",
                what: "hard-coded credential",
                line: number,
                code: line
                    .replace(value.as_str(), &mask(value.as_str()))
                    .trim()
                    .to_owned(),
                name: name.as_str().to_owned(),
                high: false,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_formats_and_masks_the_value() {
        let found = scan("const k = 'sk_live_51FixtureOnlyNotARealKey9Qx7';");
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
}
