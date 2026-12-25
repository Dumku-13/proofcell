//! Reading responses: error signatures, comparisons, and the markers that
//! detectors plant and replays look for.

use regex::Regex;
use std::sync::LazyLock;

/// A host name only this scan could have invented, so a `Location` naming
/// it can only be an open redirect this scan itself planted.
pub(crate) mod markers {
    pub const REDIRECT_HOST: &str = "pc-redirect.invalid";
}

fn rx(pattern: &str) -> Regex {
    // The patterns are constants, and the tests build every one of them.
    #[allow(clippy::unwrap_used)]
    Regex::new(pattern).unwrap()
}

static SQL_ERROR: LazyLock<Regex> = LazyLock::new(|| {
    rx(
        // Bare "unterminated quoted string" and "unclosed quotation mark"
        // used to be in this list; both are generic enough that a shell's
        // own syntax error for a lone quote (from a command-injection
        // probe, say) can say the same thing. The longer, database-specific
        // phrasings below (with "at or near", or naming the character
        // string) are not things a shell says, so they stay.
        r#"(?i)sqlite_(error|constraint)|SqliteError|ERR_SQLITE|unrecognized token|incomplete input|near \\?"[^"]{0,80}\\?": syntax error|you have an error in your sql syntax|ER_PARSE_ERROR|pymysql\.err\.ProgrammingError: \(1064|(psycopg2?\.errors\.|asyncpg\.exceptions\.Postgres)SyntaxError|syntax error at or near|unterminated quoted (string|identifier) at or near|unclosed quotation mark (after|before) the character string|SQLSTATE\[|ORA-0\d{4}|PSQLException|SequelizeDatabaseError"#,
    )
});

/// The database error text in a response or log, if any.
pub(crate) fn sql_error(text: &str) -> Option<&str> {
    SQL_ERROR.find(text).map(|m| m.as_str())
}

static STACK: LazyLock<Regex> = LazyLock::new(|| {
    rx(
        r#"\bat\s+(?:[^\s()<>]+(?:\s[^\s()<>]+){0,3}\s+)?\(?(?:file://)?(?:/|[A-Za-z]:\\|node:)[^\s():<>]*:\d+:\d+|"stack"\s*:\s*"|Traceback \(most recent call last\)|File \\?"[^"\\\n]+\.py\\?", line \d+, in "#,
    )
});

/// A stack trace that reached the client.
pub(crate) fn stack_trace(text: &str) -> Option<String> {
    let plain = text.replace("&nbsp;", " ").replace("<br>", "\n");
    STACK.find(&plain).map(|m| m.as_str().trim().to_owned())
}

static VOLATILE: LazyLock<Regex> =
    LazyLock::new(|| rx(r"[0-9a-fA-F]{8}-[0-9a-fA-F-]{27}|\d{4}-\d\d-\d\dT[\d:.]+Z?|\b\d{9,}\b"));

static MISSING: LazyLock<Regex> = LazyLock::new(|| {
    rx(
        r"(?:ENOENT: no such file or directory, \w+|FileNotFoundError: \[Errno 2\] No such file or directory:) (?:'|&#39;|&#x27;)([^'&\n]{1,200})(?:'|&#39;|&#x27;)",
    )
});

/// The file of the project an error says it did not find.
pub(crate) fn missing_file(text: &str) -> Option<&str> {
    let path = MISSING.captures(text)?.get(1)?.as_str();
    let path = path.trim_start_matches("/app/").trim_start_matches("./");
    (!path.starts_with('/')).then_some(path)
}

static UNREACHABLE: LazyLock<Regex> = LazyLock::new(|| {
    rx(
        r"\b(ECONNREFUSED|ENOTFOUND|EAI_AGAIN|ENETUNREACH|EHOSTUNREACH)\b|ConnectionRefusedError|socket\.gaierror|httpx\.Connect(Error|Timeout)|\[Errno 1(01|11|13)\]|Name or service not known|Temporary failure in name resolution",
    )
});

static NO_PACKAGE: LazyLock<Regex> = LazyLock::new(|| {
    rx(r"(?:Cannot find (?:module|package)|No module named) (?:'|&#39;|&#x27;)([^'&\n]{1,200})")
});

/// Why an error looks like the sandbox's doing and not the request's: it has no way to other
/// hosts and may lack a service, a package or a file of the real setup. `value` is what the
/// input ordinarily holds: a file or package named after it was chosen by the request.
pub(crate) fn sandbox_failure(text: &str, value: &str) -> Option<&'static str> {
    let chosen = |name: &str| value.len() >= 3 && name.contains(value);
    if UNREACHABLE.is_match(text) {
        return Some("another host or service could not be reached");
    }
    let package = NO_PACKAGE.captures(text).and_then(|c| c.get(1));
    if package.is_some_and(|name| !chosen(name.as_str())) {
        return Some("a package is missing");
    }
    missing_file(text)
        .filter(|path| !chosen(path))
        .map(|_| "a file is missing")
}

/// A body with the parts that change between identical requests blanked out.
pub(crate) fn shape(body: &str) -> String {
    VOLATILE.replace_all(body, "#").into_owned()
}

/// Removes the input's own reflections, so two answers can be compared by what
/// the server did and not by what it echoed.
pub(crate) fn without_echo(body: &str, sent: &str) -> String {
    let mut out = shape(body);
    if sent.len() < 2 {
        return out;
    }
    let html = sent
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let forms = [
        html.replace('\'', "&#39;").replace('"', "&quot;"),
        html.replace('\'', "&#x27;").replace('"', "&quot;"),
        html,
        serde_json::Value::from(sent)
            .to_string()
            .trim_matches('"')
            .to_owned(),
        super::request::encode(sent),
        sent.to_owned(),
    ];
    for form in forms {
        out = out.replace(&shape(&form), "");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_database_errors() {
        assert!(sql_error(r#"{"error":"unrecognized token: \"'%\""}"#).is_some());
        assert!(sql_error(r#"near \"x\": syntax error"#).is_some());
        assert!(sql_error("error: syntax error at or near \"'\"").is_some());
        assert!(sql_error("Your search had no results").is_none());
        // A shell's own complaint about a lone quote, not a database's.
        assert!(sql_error("/bin/sh: 1: Syntax error: Unterminated quoted string").is_none());
        // The database-specific forms of the same complaint still match.
        assert!(sql_error("error: unterminated quoted string at or near \"'foo\"").is_some());
        assert!(sql_error("Unclosed quotation mark after the character string ''.").is_some());
    }

    #[test]
    fn recognises_stack_traces_in_json_and_express_html() {
        assert!(stack_trace(r#"{"stack":"Error: x\n  at a"}"#).is_some());
        let html = "<pre>SyntaxError: x<br> &nbsp; &nbsp;at parse (/app/node_modules/body-parser/lib/types/json.js:77:19)</pre>";
        assert!(stack_trace(html).is_some());
        assert!(stack_trace("meet me at 10:30:00").is_none());
    }

    #[test]
    fn recognises_the_errors_of_python_database_drivers() {
        for text in [
            r#"sqlite3.OperationalError: near "x": syntax error"#,
            r#"sqlite3.OperationalError: incomplete input"#,
            r#"psycopg.errors.SyntaxError: syntax error at or near "x""#,
            "psycopg2.errors.SyntaxError",
            "asyncpg.exceptions.PostgresSyntaxError",
            "sqlalchemy.exc.ProgrammingError: unterminated quoted identifier at or near",
            r#"pymysql.err.ProgrammingError: (1064, "check the manual")"#,
        ] {
            assert!(sql_error(text).is_some(), "{text}");
        }
        // Errors of the same drivers that say nothing about the statement's syntax.
        assert!(sql_error("sqlite3.OperationalError: database is locked").is_none());
        assert!(sql_error(r#"pymysql.err.ProgrammingError: (1146, "no such table")"#).is_none());
    }

    #[test]
    fn recognises_python_tracebacks() {
        let whole = "Traceback (most recent call last):\n  File \"/app/a.py\", line 3, in f";
        assert!(stack_trace(whole).is_some());
        let frames = r#"{"trace":["  File \"/app/routers/a.py\", line 3, in search\n"]}"#;
        assert!(stack_trace(frames).is_some(), "{frames}");
        assert!(stack_trace(r#"See File "notes.py" for the line"#).is_none());
    }

    #[test]
    fn echo_is_removed_in_every_encoding() {
        assert_eq!(without_echo("a <b> &lt;b&gt; %3Cb%3E z", "<b>"), "a    z");
    }
}
