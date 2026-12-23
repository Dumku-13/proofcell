//! Turns a session result into Markdown or HTML. Everything that came from the tested
//! application or its source is untrusted and is escaped or fenced.

use pc_core::{Access, CheckOutcome, Evidence, Finding, SessionResult, Severity};
use std::fmt::Write;

fn severity(s: Severity) -> &'static str {
    match s {
        Severity::Critical => "Critical",
        Severity::High => "High",
        Severity::Medium => "Medium",
        Severity::Low => "Low",
        Severity::Info => "Info",
    }
}

fn outcome(o: CheckOutcome) -> &'static str {
    match o {
        CheckOutcome::Passed => "Passed",
        CheckOutcome::Failed => "Failed",
        CheckOutcome::Inconclusive => "Inconclusive",
        CheckOutcome::Skipped => "Skipped",
    }
}

fn access(a: Access) -> &'static str {
    match a {
        Access::Allow => "allow",
        Access::Deny => "deny",
        Access::Unknown => "unknown",
    }
}

/// The serde name of a unit variant, e.g. a role.
fn word<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

fn request_text(e: &Evidence) -> Option<String> {
    let r = e.request.as_ref()?;
    let mut text = format!("{} {}\n", r.method, r.path);
    for (k, v) in &r.headers {
        let _ = writeln!(text, "{k}: {v}");
    }
    if let Some(body) = &r.body {
        let _ = write!(text, "\n{}", shorten(body));
    }
    Some(text)
}

fn response_text(e: &Evidence) -> Option<String> {
    let r = e.response.as_ref()?;
    let mut text = format!("{} ({} ms)\n", r.status, r.duration_ms);
    for (k, v) in &r.headers {
        let _ = writeln!(text, "{k}: {v}");
    }
    let _ = write!(text, "\n{}", shorten(&r.body));
    Some(text)
}

fn shorten(body: &str) -> String {
    const MAX: usize = 4000;
    if body.len() <= MAX {
        return body.to_owned();
    }
    let cut = &body[..body.floor_char_boundary(MAX)];
    format!("{cut}\n[cut, {} bytes in total]", body.len())
}

fn trace_text(e: &Evidence) -> Option<String> {
    (!e.trace.is_empty()).then(|| {
        e.trace
            .iter()
            .map(|s| format!("{}:{}  {}\n    {}", s.file, s.line, s.note, s.code))
            .collect::<Vec<_>>()
            .join("\n")
    })
}

fn location(f: &Finding) -> Option<String> {
    let file = f.file.as_ref()?;
    Some(
        f.line
            .map_or_else(|| file.clone(), |l| format!("{file}:{l}")),
    )
}

/// One sentence that never overstates what was tested.
fn summary(r: &SessionResult) -> String {
    let count = |o| r.checks.iter().filter(|c| c.outcome == o).count();
    let proven = count(CheckOutcome::Passed) + count(CheckOutcome::Failed);
    let unproven = count(CheckOutcome::Inconclusive) + count(CheckOutcome::Skipped);
    let mut text = format!(
        "{} findings from {} checks and {} requests.",
        r.findings.len(),
        proven,
        r.request_count
    );
    if unproven > 0 {
        let _ = write!(
            text,
            " {unproven} further checks were skipped or inconclusive, so they prove nothing."
        );
    }
    let mut outcomes = pc_core::CheckCounts::default();
    r.checks.iter().for_each(|c| outcomes.add(c.outcome));
    if outcomes.mostly_unproven() {
        // First, or the figures would be read as a clean result.
        text.insert_str(
            0,
            "Most checks could not tell whether the endpoint is safe, so this is not a clean result. ",
        );
    }
    if r.session.status != pc_core::SessionStatus::Completed {
        let _ = write!(
            text,
            " This run did not complete (status: {}), so results are partial.",
            word(&r.session.status)
        );
    }
    text
}

/// A fence longer than any run of backticks inside the text, so content cannot close it.
fn fenced(text: &str) -> String {
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest.max(2) + 1);
    format!("{fence}\n{text}\n{fence}\n")
}

/// Inline text for Markdown: no markup, no HTML, one line. Only code spans of plain
/// names, such as `req.body`, stay as they are.
fn md(text: &str) -> String {
    let parts: Vec<&str> = text.split('`').collect();
    let plain = |p: &str| {
        !p.is_empty()
            && p.chars()
                .all(|c| c.is_ascii_alphanumeric() || " _.$:/()=-".contains(c))
    };
    let spans = parts.len() % 2 == 1 && parts.iter().skip(1).step_by(2).all(|p| plain(p));
    if !spans {
        return md_escape(text);
    }
    parts
        .iter()
        .enumerate()
        .map(|(i, part)| {
            if i % 2 == 1 {
                format!("`{part}`")
            } else {
                md_escape(part)
            }
        })
        .collect()
}

fn md_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\n' | '\r' => out.push(' '),
            '<' => out.push_str("&lt;"),
            '&' => out.push_str("&amp;"),
            '\\' | '`' | '*' | '_' | '[' | ']' | '|' | '#' | '!' => {
                out.push('\\');
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    out
}

pub fn markdown(r: &SessionResult) -> String {
    let mut o = String::new();
    let _ = writeln!(o, "# Security test: {}\n", md(&r.session.endpoint_id));
    let _ = writeln!(o, "- Project: {}", md(&r.project_name));
    let _ = writeln!(
        o,
        "- Started: {}",
        r.session.created_at.format("%Y-%m-%d %H:%M UTC")
    );
    let _ = writeln!(o, "- Status: {}", word(&r.session.status));
    if let Some(e) = &r.session.error {
        let _ = writeln!(o, "- Error: {}", md(e));
    }
    for w in &r.session.warnings {
        let _ = writeln!(o, "- Warning: {}", md(w));
    }
    let _ = writeln!(o, "\n{}\n\n## Findings\n", summary(r));
    if r.findings.is_empty() {
        let _ = writeln!(o, "None.\n");
    }
    for (i, f) in r.findings.iter().enumerate() {
        let _ = writeln!(
            o,
            "### {}. {}: {}\n",
            i + 1,
            severity(f.severity),
            md(&f.title)
        );
        let _ = writeln!(o, "- Rule: {} ({})", md(&f.rule_id), md(&f.cwe));
        let _ = writeln!(o, "- Confidence: {}", word(&f.confidence));
        if let Some(l) = location(f) {
            let _ = writeln!(o, "- Location: {}", md(&l));
        }
        if let Some(p) = &f.param {
            let _ = writeln!(o, "- Input: {}", md(p));
        }
        let _ = writeln!(o, "\n{}\n", md(&f.description));
        if let Some(n) = &f.evidence.note {
            let _ = writeln!(o, "Proof: {}\n", md(n));
        }
        for (name, text) in [
            ("Request", request_text(&f.evidence)),
            ("Response", response_text(&f.evidence)),
            ("Path through the code", trace_text(&f.evidence)),
        ] {
            if let Some(text) = text {
                let _ = writeln!(o, "{name}:\n\n{}", fenced(&text));
            }
        }
        let _ = writeln!(o, "Fix: {}\n", md(&f.recommendation));
    }
    if let Some(m) = &r.matrix {
        let _ = writeln!(
            o,
            "## Authorization matrix\n\nExpectations: {}\n",
            md(&m.basis)
        );
        let _ = writeln!(
            o,
            "| Identity | Resource of | Expected | Actual | Status |\n|---|---|---|---|---|"
        );
        for c in &m.cells {
            let _ = writeln!(
                o,
                "| {} | {} | {} | {}{} | {} |",
                word(&c.identity),
                c.resource_owner.map_or("-".into(), |x| word(&x)),
                access(c.expected),
                access(c.actual),
                if c.violation { " **(violation)**" } else { "" },
                c.status.map_or("-".into(), |s| s.to_string()),
            );
        }
        o.push('\n');
    }
    let _ = writeln!(
        o,
        "## Checks\n\n| Check | Result | Requests | Note |\n|---|---|---|---|"
    );
    for c in &r.checks {
        let _ = writeln!(
            o,
            "| {} | {} | {} | {} |",
            md(&c.title),
            outcome(c.outcome),
            c.requests,
            md(c.note.as_deref().unwrap_or("")),
        );
    }
    if let Some(s) = &r.sandbox {
        let _ = writeln!(
            o,
            "\n## Sandbox\n\nImage {}, user {}, internet access: {}, memory limit {} MB, {} source files included, {} left out.",
            md(&s.image),
            md(&s.user),
            if s.internet_access { "yes" } else { "no" },
            s.memory_limit_bytes / 1024 / 1024,
            s.files_included,
            s.files_excluded,
        );
    }
    o
}

fn esc(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

/// Escaped text in which `name` becomes code. Our own texts use that form; content from the
/// tested app may too, which is harmless, because everything is escaped first.
fn rich(text: &str) -> String {
    let text = esc(text);
    let parts: Vec<&str> = text.split('`').collect();
    if parts.len().is_multiple_of(2) {
        return text; // An unpaired backtick: leave it all alone.
    }
    parts
        .iter()
        .enumerate()
        .map(|(i, part)| {
            if i % 2 == 1 {
                format!("<code>{part}</code>")
            } else {
                (*part).to_owned()
            }
        })
        .collect()
}

const STYLE: &str = "
:root{color-scheme:light}*{box-sizing:border-box}
body{font:15px/1.55 system-ui,sans-serif;color:#1b1f24;background:#fff;max-width:920px;margin:0 auto;padding:48px 24px}
h1{font-size:26px;line-height:1.25;margin:0 0 8px;overflow-wrap:anywhere}h2{font-size:18px;margin:44px 0 12px;padding-bottom:6px;border-bottom:1px solid #d5dae0}
h3{font-size:16px;margin:0 0 6px;overflow-wrap:anywhere}h4{font-size:13px;margin:16px 0 4px;color:#4a5460}
p{margin:8px 0;overflow-wrap:anywhere}.meta{color:#4a5460;margin:0 0 20px}
code{font:.92em ui-monospace,Consolas,monospace;background:#eef1f4;border-radius:3px;padding:1px 4px}
pre{font:12.5px/1.5 ui-monospace,Consolas,monospace;background:#f4f6f8;border:1px solid #e1e5ea;border-radius:4px;padding:12px;margin:0;white-space:pre-wrap;overflow-wrap:anywhere}
table{border-collapse:collapse;width:100%;font-size:14px}th,td{text-align:left;padding:7px 10px 7px 0;border-bottom:1px solid #e1e5ea;vertical-align:top;overflow-wrap:anywhere}th{color:#4a5460;font-weight:600}
article{padding:20px 0;border-top:1px solid #e1e5ea}article:first-of-type{border-top:0}
.sev{display:inline-block;min-width:64px;font-size:12px;font-weight:600;padding:2px 8px;border-radius:3px;margin-right:8px;text-align:center;color:#fff}
.critical{background:#a3123a}.high{background:#b5440c}.medium{background:#8a6100}.low{background:#2b5fa8}.info{background:#5a6572}
.bad{color:#a3123a;font-weight:600}
@media print{body{padding:0}article,tr{break-inside:avoid}}
";

pub fn html(r: &SessionResult) -> String {
    let mut o = String::new();
    let title = esc(&r.session.endpoint_id);
    let _ = write!(
        o,
        "<!doctype html><html lang=\"en\"><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>Security test: {title}</title><style>{STYLE}</style><h1>{title}</h1><p class=\"meta\">{} · {} · {}</p><p>{}</p>",
        esc(&r.project_name),
        r.session.created_at.format("%Y-%m-%d %H:%M UTC"),
        esc(&word(&r.session.status)),
        esc(&summary(r)),
    );
    if let Some(e) = &r.session.error {
        let _ = write!(o, "<p class=\"bad\">{}</p>", esc(e));
    }
    for w in &r.session.warnings {
        let _ = write!(o, "<p class=\"bad\">Warning: {}</p>", esc(w));
    }
    o.push_str("<h2>Findings</h2>");
    if r.findings.is_empty() {
        o.push_str("<p>None.</p>");
    }
    for f in &r.findings {
        let sev = severity(f.severity);
        let mut meta = vec![
            esc(&f.rule_id),
            esc(&f.cwe),
            format!("{} confidence", word(&f.confidence)),
        ];
        meta.extend(location(f).map(|l| esc(&l)));
        meta.extend(f.param.as_ref().map(|p| format!("input {}", esc(p))));
        let _ = write!(
            o,
            "<article><h3><span class=\"sev {}\">{sev}</span>{}</h3><p class=\"meta\">{}</p><p>{}</p>",
            sev.to_lowercase(),
            rich(&f.title),
            meta.join(" · "),
            rich(&f.description),
        );
        if let Some(n) = &f.evidence.note {
            let _ = write!(o, "<h4>Proof</h4><p>{}</p>", rich(n));
        }
        for (name, text) in [
            ("Request", request_text(&f.evidence)),
            ("Response", response_text(&f.evidence)),
            ("Path through the code", trace_text(&f.evidence)),
        ] {
            if let Some(text) = text {
                let _ = write!(o, "<h4>{name}</h4><pre>{}</pre>", esc(&text));
            }
        }
        let _ = write!(
            o,
            "<h4>Fix</h4><p>{}</p></article>",
            rich(&f.recommendation)
        );
    }
    if let Some(m) = &r.matrix {
        let _ = write!(
            o,
            "<h2>Authorization matrix</h2><p>Expectations: {}</p><table><tr><th>Identity<th>Resource of<th>Expected<th>Actual<th>Status</tr>",
            esc(&m.basis)
        );
        for c in &m.cells {
            let _ = write!(
                o,
                "<tr><td>{}<td>{}<td>{}<td{}>{}<td>{}</tr>",
                word(&c.identity),
                c.resource_owner.map_or("–".into(), |x| word(&x)),
                access(c.expected),
                if c.violation { " class=\"bad\"" } else { "" },
                if c.violation {
                    "allow (violation)"
                } else {
                    access(c.actual)
                },
                c.status.map_or("–".into(), |s| s.to_string()),
            );
        }
        o.push_str("</table>");
    }
    o.push_str("<h2>Checks</h2><table><tr><th>Check<th>Result<th>Requests<th>Note</tr>");
    for c in &r.checks {
        let _ = write!(
            o,
            "<tr><td>{}<td{}>{}<td>{}<td>{}</tr>",
            esc(&c.title),
            if c.outcome == CheckOutcome::Failed {
                " class=\"bad\""
            } else {
                ""
            },
            outcome(c.outcome),
            c.requests,
            esc(c.note.as_deref().unwrap_or("")),
        );
    }
    o.push_str("</table>");
    if let Some(s) = &r.sandbox {
        let _ = write!(
            o,
            "<h2>Sandbox</h2><table><tr><td>Image<td>{}</tr><tr><td>User<td>{}</tr><tr><td>Internet access<td>{}</tr><tr><td>Memory limit<td>{} MB</tr><tr><td>Source files<td>{} included, {} left out</tr></table>",
            esc(&s.image),
            esc(&s.user),
            if s.internet_access { "yes" } else { "no" },
            s.memory_limit_bytes / 1024 / 1024,
            s.files_included,
            s.files_excluded,
        );
    }
    o.push_str("</html>");
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fence_outgrows_backticks_in_the_content() {
        let text = fenced("a\n````\n# injected");
        assert!(text.starts_with("`````\n") && text.ends_with("`````\n"));
    }

    #[test]
    fn inline_text_cannot_add_markup() {
        assert_eq!(md("<img>\n# x [a](b)"), "&lt;img> \\# x \\[a\\](b)");
        assert_eq!(esc("<a href='x'>"), "&lt;a href=&#39;x&#39;&gt;");
    }

    #[test]
    fn code_spans_are_kept_and_stay_harmless() {
        assert_eq!(rich("from `q`"), "from <code>q</code>");
        assert_eq!(rich("`<b>`"), "<code>&lt;b&gt;</code>");
        assert_eq!(rich("a ` b"), "a ` b");
        assert_eq!(md("use `req.body` *now*"), "use `req.body` \\*now\\*");
        assert_eq!(md("`<img>`"), "\\`&lt;img>\\`");
    }
}
