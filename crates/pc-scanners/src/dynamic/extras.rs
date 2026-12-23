//! Command injection, path traversal and reflected XSS: each proves itself
//! with something an unexploited handler could never produce — a marker a
//! shell command printed, a planted file's exact content, or a payload that
//! comes back from an HTML page with its own angle brackets intact.

use super::injection::probe;
use super::request::Baseline;
use super::runner::{Channel, Draft, Meta, Runner, Stop};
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

/// A number only a shell that actually evaluates `$(( ))` arithmetic could
/// produce: the literal expression sent names two operands, never their
/// product, so no amount of reflecting the raw input back can print it.
/// This needs no reflection-detection heuristics at all, unlike a fixed
/// marker string, which a handler that merely echoes its input back (an
/// error message naming an unknown file, say) would contain too.
fn computed_product() -> (u32, u32, u64) {
    let bits = Uuid::new_v4().as_u128();
    let a = 10_000 + (bits % 9_000) as u32;
    let b = 20_000 + ((bits >> 32) % 9_000) as u32;
    (a, b, u64::from(a) * u64::from(b))
}

async fn command_injection(r: &mut Runner<'_>, base: &Baseline) -> Result<(), Stop> {
    let (a, b, product) = computed_product();
    let proof = product.to_string();
    let value = base.spec.value(&base.inputs[0]);
    let expr = format!("$(({a}*{b}))");
    let payloads = [
        format!("{value}; echo {expr}"),
        format!("{value} && echo {expr}"),
        format!("{value} | echo {expr}"),
        format!("{value}\necho {expr}"),
        format!("{value}`echo {expr}`"),
        format!("{value}$(echo {expr})"),
    ];
    for input in &base.inputs {
        for payload in &payloads {
            let reply = probe(r, base, base.spec.with(input, payload.clone())).await?;
            let seen_body = reply.body().contains(&proof);
            let seen_logs = reply.logs.iter().any(|l| l.contains(&proof));
            if !seen_body && !seen_logs {
                continue;
            }
            // Repeat before believing it: the marker must not be a coincidence.
            let again = probe(r, base, base.spec.with(input, payload.clone())).await?;
            let again_body = again.body().contains(&proof);
            let again_logs = again.logs.iter().any(|l| l.contains(&proof));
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
                    "The `{}` value is run as part of a shell command: a value that only appends `echo $(({a}*{b}))` made the computed product {proof} appear in {channel}, twice. The literal expression was never sent, so only a shell that evaluated it could have produced that number.",
                    input.name
                ),
                recommendation: "Run the program directly with an argument list (`execFile`), never through a shell, and validate the value against an allow-list first.".into(),
                request: reply.request.clone(),
                response: reply.response.clone(),
                note: Some(format!("computed result seen in {channel}, repeated")),
                // Only recorded when the proof is in the response body: a
                // replay can check for it there, but has no access to the
                // application log a log-only proof would need instead.
                highlights: if seen_body { vec![proof.clone()] } else { Vec::new() },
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
                r.account_for_canary(&canary.value, Channel::Response);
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
