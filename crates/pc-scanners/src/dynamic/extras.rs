//! Command injection, path traversal and reflected XSS: each proves itself
//! with something an unexploited handler could never produce — a marker a
//! shell command printed, a planted file's exact content, or a payload that
//! comes back from an HTML page with its own angle brackets intact.

use super::injection::probe;
use super::request::Baseline;
use super::runner::{Draft, Meta, Reply, Runner, Stop};
use pc_core::{Confidence, Severity, Suite};
use uuid::Uuid;

const fn meta(rule_id: &'static str, title: &'static str) -> Meta {
    Meta {
        rule_id,
        title,
        suite: Suite::Injection,
    }
}

const COMMAND: Meta = meta("cmdi.marker", "Command injection");
const PATH: Meta = meta("path.traversal", "Path traversal");
const XSS: Meta = meta("xss.reflected", "Reflected cross-site scripting");

pub(crate) async fn run(r: &mut Runner<'_>, base: &Baseline) -> Result<(), Stop> {
    for (meta, able) in [
        (COMMAND, true),
        (PATH, !r.file_canaries().is_empty()),
        (XSS, true),
    ] {
        r.begin(meta);
        let result = if base.inputs.is_empty() {
            r.inconclusive("the endpoint has no input that analysis could find");
            Ok(())
        } else if !able {
            r.inconclusive("the sandbox planted no file canary to read back");
            Ok(())
        } else {
            match meta.rule_id {
                "cmdi.marker" => command_injection(r, base).await,
                "path.traversal" => path_traversal(r, base).await,
                _ => reflected_xss(r, base).await,
            }
        };
        r.finish(result)?;
    }
    Ok(())
}

/// A short token that cannot appear in an unexploited response by chance.
fn token() -> String {
    Uuid::new_v4().simple().to_string()[..12].to_owned()
}

async fn command_injection(r: &mut Runner<'_>, base: &Baseline) -> Result<(), Stop> {
    let marker = format!("pcout{}", token());
    let value = base.spec.value(&base.inputs[0]);
    let payloads = [
        format!("{value}; echo {marker}"),
        format!("{value} && echo {marker}"),
        format!("{value} | echo {marker}"),
        format!("{value}\necho {marker}"),
        format!("{value}`echo {marker}`"),
        format!("{value}$(echo {marker})"),
    ];
    // What the shell command itself looks like, as typed. A handler that
    // just echoes its input back (an error message naming an unknown file,
    // say) still contains this exact text, since neither "echo" nor the
    // marker has a character that HTML- or shell-escaping would touch.
    // Real execution runs the command instead of printing it, so only the
    // marker comes out, never still attached to the word "echo".
    let command = format!("echo {marker}");
    for input in &base.inputs {
        for payload in &payloads {
            let reply = probe(r, base, base.spec.with(input, payload.clone())).await?;
            let has_marker_alone = |text: &str| text.contains(&marker) && !text.contains(&command);
            let seen_body = has_marker_alone(reply.body());
            let seen_logs = reply.logs.iter().any(|l| has_marker_alone(l));
            if !seen_body && !seen_logs {
                continue;
            }
            // Repeat before believing it: the marker must not be a coincidence.
            let again = probe(r, base, base.spec.with(input, payload.clone())).await?;
            let again_body = has_marker_alone(again.body());
            let again_logs = again.logs.iter().any(|l| has_marker_alone(l));
            if !again_body && !again_logs {
                continue;
            }
            let channel = if seen_body {
                "the response"
            } else {
                "the application log"
            };
            r.report(Draft {
                rule_id: COMMAND.rule_id,
                title: format!("Command injection in {} parameter `{}`", input.place(), input.name),
                severity: Severity::Critical,
                confidence: if seen_body { Confidence::High } else { Confidence::Medium },
                cwe: "CWE-78",
                param: Some(input.name.clone()),
                key: vec!["cmdi".into(), input.key()],
                description: format!(
                    "The `{}` value is run as part of a shell command: a value that only appends `echo {marker}` made that exact text appear in {channel}, twice.",
                    input.name
                ),
                recommendation: "Run the program directly with an argument list (`execFile`), never through a shell, and validate the value against an allow-list first.".into(),
                request: reply.request.clone(),
                response: reply.response.clone(),
                note: Some(format!("marker seen in {channel}, repeated")),
                highlights: vec![marker.clone()],
            });
            return Ok(());
        }
    }
    Ok(())
}

/// How many `../` to try escaping with: enough for any plausible base depth.
const TRAVERSAL_DEPTHS: [usize; 3] = [4, 8, 12];

async fn path_traversal(r: &mut Runner<'_>, base: &Baseline) -> Result<(), Stop> {
    let canaries = r.file_canaries();
    for input in &base.inputs {
        for canary in &canaries {
            let absolute = canary.location.trim_start_matches('/');
            let mut candidates: Vec<String> = vec![canary.location.clone()];
            for depth in TRAVERSAL_DEPTHS {
                candidates.push(format!("{}{absolute}", "../".repeat(depth)));
                candidates.push(format!("{}{absolute}", "..%2f".repeat(depth)));
            }
            for payload in candidates {
                let reply = probe(r, base, base.spec.with(input, payload.clone())).await?;
                if !reply.body().contains(&canary.value) {
                    continue;
                }
                let again = probe(r, base, base.spec.with(input, payload.clone())).await?;
                if !again.body().contains(&canary.value) {
                    continue;
                }
                r.report(Draft {
                    rule_id: PATH.rule_id,
                    title: format!("Path traversal in {} parameter `{}`", input.place(), input.name),
                    severity: Severity::High,
                    confidence: Confidence::High,
                    cwe: "CWE-22",
                    param: Some(input.name.clone()),
                    key: vec!["path".into(), input.key()],
                    description: format!(
                        "The `{}` value chooses a file to read. A value that walks out of the intended folder returned the exact content of a file planted outside it, twice.",
                        input.name
                    ),
                    recommendation: "Reduce the value with `path.basename` before using it, or resolve it and reject any result outside the intended folder.".into(),
                    request: reply.request.clone(),
                    response: reply.response.clone(),
                    note: Some("planted file content returned verbatim, repeated".into()),
                    highlights: vec![canary.value.clone()],
                });
                // This is what the canary suite would otherwise also flag as
                // an unexplained leak of the same value; one finding for it.
                r.account_for_canary(&canary.value);
                return Ok(());
            }
        }
    }
    Ok(())
}

/// Content types that are rendered as HTML (reflection elsewhere, e.g. JSON,
/// cannot run script and is not what this check proves).
fn renders_html(content_type: Option<&str>) -> bool {
    match content_type {
        Some(ct) => {
            let ct = ct.to_ascii_lowercase();
            ct.contains("html") || ct.contains("xml") || ct.is_empty()
        }
        // Express defaults an unset type to text/html for a string body.
        None => true,
    }
}

async fn reflected_xss(r: &mut Runner<'_>, base: &Baseline) -> Result<(), Stop> {
    for input in &base.inputs {
        let tag = format!("pcx{}", token());
        let payload = format!("<{tag}>");
        let reply = probe(r, base, base.spec.with(input, payload.clone())).await?;
        if !renders_html(reply.header("content-type")) {
            continue;
        }
        if !reply.body().contains(&payload) {
            continue;
        }
        let again = probe(r, base, base.spec.with(input, payload.clone())).await?;
        if !again.body().contains(&payload) {
            continue;
        }
        r.report(Draft {
            rule_id: XSS.rule_id,
            title: format!("Reflected XSS in {} parameter `{}`", input.place(), input.name),
            severity: Severity::High,
            confidence: Confidence::High,
            cwe: "CWE-79",
            param: Some(input.name.clone()),
            key: vec!["xss".into(), input.key()],
            description: format!(
                "The `{}` value is written into an HTML response without encoding: a value containing `<` and `>` came back unescaped, twice.",
                input.name
            ),
            recommendation: "Escape the value for HTML before writing it into the page, or send it with a non-HTML content type.".into(),
            request: reply.request.clone(),
            response: reply.response.clone(),
            note: Some("unencoded reflection, repeated".into()),
            highlights: vec![payload],
        });
        return Ok(());
    }
    Ok(())
}
