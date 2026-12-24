//! Command injection, path traversal and reflected XSS: each proves itself
//! with something an unexploited handler could never produce — a marker a
//! shell command printed, a planted file's exact content, or a payload that
//! comes back from an HTML page with its own angle brackets intact.

use super::injection::probe;
use super::request::Baseline;
use super::response::markers;
use super::runner::{Channel, Draft, Meta, Runner, Stop};
use pc_core::{Confidence, Severity, Suite};
use std::time::Duration;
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
const SSRF: Meta = meta("ssrf.callback", "Server-side request forgery");
const REDIRECT: Meta = meta("redirect.open", "Open redirect");
const HEADER: Meta = meta("header.injection", "Header or cookie injection");

pub(crate) async fn run(r: &mut Runner<'_>, base: &Baseline) -> Result<(), Stop> {
    let has_callback = r.ctx.target.callback_url().is_some();
    for (meta, able, why_not) in [
        (COMMAND, true, ""),
        (
            PATH,
            !r.file_canaries().is_empty(),
            "the sandbox planted no file canary to read back",
        ),
        (XSS, true, ""),
        (
            SSRF,
            has_callback,
            "the sandbox has no callback listener for this target",
        ),
        (REDIRECT, true, ""),
        (HEADER, true, ""),
    ] {
        if base.inputs.is_empty() {
            r.skip(meta, base.no_input_reason());
            continue;
        }
        if !able {
            r.skip(meta, why_not);
            continue;
        }
        r.begin(meta);
        let result = {
            match meta.rule_id {
                "cmdi.marker" => command_injection(r, base).await,
                "path.traversal" => path_traversal(r, base).await,
                "xss.reflected" => reflected_xss(r, base).await,
                "ssrf.callback" => ssrf(r, base).await,
                "redirect.open" => open_redirect(r, base).await,
                _ => header_injection(r, base).await,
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
                r.inconclusive(format!(
                    "a payload in {} `{}` succeeded once and not again",
                    input.place(),
                    input.name
                ));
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
                note: Some(format!("Computed result seen in {channel}, repeated")),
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
                    r.inconclusive(format!(
                        "a payload in {} `{}` succeeded once and not again",
                        input.place(),
                        input.name
                    ));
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
                    note: Some("Planted file content returned verbatim, repeated".into()),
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
            r.inconclusive(format!(
                "a payload in {} `{}` succeeded once and not again",
                input.place(),
                input.name
            ));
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
            note: Some("Unencoded reflection, repeated".into()),
            highlights: vec![payload],
        });
        return Ok(());
    }
    Ok(())
}

/// A token-bearing callback URL only this sandbox's listener answers to; a
/// request the application itself makes there, and only there, proves it
/// followed an attacker-chosen destination server-side.
async fn ssrf(r: &mut Runner<'_>, base: &Baseline) -> Result<(), Stop> {
    let Some(base_url) = r.ctx.target.callback_url() else {
        r.inconclusive("the sandbox has no callback listener for this target");
        return Ok(());
    };
    let probe_token = token();
    let payloads = [
        format!("{base_url}/{probe_token}"),
        format!("{base_url}/{probe_token}/"),
    ];
    for input in &base.inputs {
        for payload in &payloads {
            let mut reply = probe(r, base, base.spec.with(input, payload.clone())).await?;
            let seen = r
                .await_callback(&mut reply, &probe_token, Duration::from_secs(3))
                .await;
            if !seen {
                continue;
            }
            // Repeat before believing it: a stray callback must not be a coincidence.
            let again_token = token();
            let again_payload = format!("{base_url}/{again_token}");
            let mut again = probe(r, base, base.spec.with(input, again_payload)).await?;
            let seen_again = r
                .await_callback(&mut again, &again_token, Duration::from_secs(3))
                .await;
            if !seen_again {
                r.inconclusive(format!(
                    "a payload in {} `{}` succeeded once and not again",
                    input.place(),
                    input.name
                ));
                continue;
            }
            r.report(Draft {
                rule_id: SSRF.rule_id,
                title: format!(
                    "Server-side request forgery in {} parameter `{}`",
                    input.place(),
                    input.name
                ),
                severity: Severity::High,
                confidence: Confidence::High,
                cwe: "CWE-918",
                param: Some(input.name.clone()),
                key: vec!["ssrf".into(), input.key()],
                description: format!(
                    "The `{}` value chooses where the server sends a request: a URL pointing at the sandbox's own callback listener made the application call it, twice, with a fresh token each time.",
                    input.name
                ),
                recommendation: "Allow only known hosts and protocols for outgoing requests, resolved and checked against the allow-list after following redirects, not just the string the caller sent.".into(),
                request: reply.request.clone(),
                response: reply.response.clone(),
                note: Some("The application called the callback listener, repeated with a fresh token".into()),
                highlights: Vec::new(),
            });
            return Ok(());
        }
    }
    Ok(())
}

/// A `Location` pointing at a host nobody could have meant to send the
/// caller to, because this scan invented it on the spot.
pub(crate) fn redirects_to_our_host(location: &str) -> bool {
    // Browsers read a backslash as a slash here.
    let trimmed = location.trim().replace('\\', "/");
    [
        format!("http://{}", markers::REDIRECT_HOST),
        format!("https://{}", markers::REDIRECT_HOST),
        format!("//{}", markers::REDIRECT_HOST),
    ]
    .iter()
    .any(|prefix| trimmed.starts_with(prefix.as_str()))
}

async fn open_redirect(r: &mut Runner<'_>, base: &Baseline) -> Result<(), Stop> {
    let payloads = [
        format!("http://{}/x", markers::REDIRECT_HOST),
        format!("//{}/x", markers::REDIRECT_HOST),
        format!("/\\{}/x", markers::REDIRECT_HOST),
        format!("https://{}/x", markers::REDIRECT_HOST),
    ];
    for input in &base.inputs {
        for payload in &payloads {
            let reply = probe(r, base, base.spec.with(input, payload.clone())).await?;
            let location = reply.header("location").unwrap_or_default();
            if !matches!(reply.status(), 301 | 302 | 303 | 307 | 308)
                || !redirects_to_our_host(location)
            {
                continue;
            }
            let location = location.to_owned();
            let again = probe(r, base, base.spec.with(input, payload.clone())).await?;
            let again_location = again.header("location").unwrap_or_default();
            if !matches!(again.status(), 301 | 302 | 303 | 307 | 308)
                || !redirects_to_our_host(again_location)
            {
                r.inconclusive(format!(
                    "a payload in {} `{}` succeeded once and not again",
                    input.place(),
                    input.name
                ));
                continue;
            }
            r.report(Draft {
                rule_id: REDIRECT.rule_id,
                title: format!("Open redirect in {} parameter `{}`", input.place(), input.name),
                severity: Severity::Medium,
                confidence: Confidence::High,
                cwe: "CWE-601",
                param: Some(input.name.clone()),
                key: vec!["redirect".into(), input.key()],
                description: format!(
                    "The `{}` value decides where the browser is sent next: a value naming a host this scan invented came back as the redirect target, twice.",
                    input.name
                ),
                recommendation: "Redirect only to local paths or to hosts on an allow-list, never to a caller-supplied absolute URL.".into(),
                request: reply.request.clone(),
                response: reply.response.clone(),
                note: Some(format!("Location: {location}, repeated")),
                highlights: vec![location],
            });
            return Ok(());
        }
    }
    Ok(())
}

/// A set-cookie delimiter that survived unescaped proves the value became
/// part of the header's own syntax rather than staying inside one field --
/// an attacker-chosen cookie attribute, however that header got built.
async fn header_injection(r: &mut Runner<'_>, base: &Baseline) -> Result<(), Stop> {
    for input in &base.inputs {
        let value = base.spec.value(input);
        let marker = format!("pchdr{}", token());
        let payload = format!("{value}; {marker}=1");
        let reply = probe(r, base, base.spec.with(input, payload.clone())).await?;
        let injected = format!("; {marker}=1");
        let seen = reply
            .response
            .as_ref()
            .map(|r| r.headers.values().any(|v| v.contains(&injected)))
            .unwrap_or(false);
        if !seen {
            continue;
        }
        let again = probe(r, base, base.spec.with(input, payload)).await?;
        let seen_again = again
            .response
            .as_ref()
            .map(|r| r.headers.values().any(|v| v.contains(&injected)))
            .unwrap_or(false);
        if !seen_again {
            r.inconclusive(format!(
                "a payload in {} `{}` succeeded once and not again",
                input.place(),
                input.name
            ));
            continue;
        }
        r.report(Draft {
            rule_id: HEADER.rule_id,
            title: format!("Header injection in {} parameter `{}`", input.place(), input.name),
            severity: Severity::Medium,
            confidence: Confidence::High,
            cwe: "CWE-113",
            param: Some(input.name.clone()),
            key: vec!["header".into(), input.key()],
            description: format!(
                "The `{}` value becomes part of a response header without encoding its delimiter: a `;` in it added an attribute of the caller's own choosing to the header, twice.",
                input.name
            ),
            recommendation: "Encode the value (encodeURIComponent, or the cookie/header library's own escaping) before it becomes part of a header, and never let input name a header.".into(),
            request: reply.request.clone(),
            response: reply.response.clone(),
            note: Some(format!("`{injected}` appeared as its own header attribute, repeated")),
            highlights: vec![injected],
        });
        return Ok(());
    }
    Ok(())
}
