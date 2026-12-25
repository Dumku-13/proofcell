//! Input validation: a handler should answer a bad request on its own terms,
//! not by crashing, leaking its internals, or trusting something it never
//! checked. Each check proves itself with a response an input-checked
//! handler could never give: a stack trace, a crash left unhandled, a
//! polluted prototype.

use super::injection::probe;
use super::request::{Baseline, Input};
use super::response::{sandbox_failure, stack_trace};
use super::runner::{Draft, Meta, Reply, Runner, Stop};
use pc_core::{Confidence, Severity, Suite};
use serde_json::json;

const fn meta(rule_id: &'static str, title: &'static str) -> Meta {
    Meta {
        rule_id,
        title,
        suite: Suite::Validation,
    }
}

const STACK_TRACE: Meta = meta("validation.stack-trace", "Error details in responses");
const MISSING_FIELD: Meta = meta("validation.missing-field", "Missing required input");
const MALFORMED_BODY: Meta = meta("validation.malformed-body", "Malformed body");
const PROTO_POLLUTION: Meta = meta("validation.prototype-pollution", "Prototype pollution");

pub(crate) async fn run(r: &mut Runner<'_>, base: &Baseline) -> Result<(), Stop> {
    for meta in [STACK_TRACE, MISSING_FIELD, MALFORMED_BODY, PROTO_POLLUTION] {
        let needs_input = meta.rule_id != "validation.malformed-body";
        if needs_input && base.inputs.is_empty() {
            r.skip(meta, base.no_input_reason());
            continue;
        }
        let needs_body = matches!(
            meta.rule_id,
            "validation.malformed-body" | "validation.prototype-pollution"
        );
        if needs_body && matches!(base.spec.method(), "GET" | "HEAD") {
            r.skip(meta, "this method has no body to send one in");
            continue;
        }
        if needs_body && base.spec.is_form() {
            r.skip(meta, "the endpoint takes a form, not JSON");
            continue;
        }
        r.begin(meta);
        if crashed(&base.reply) && meta.rule_id != STACK_TRACE.rule_id {
            r.inconclusive(
                "the ordinary request already ends in a server error, so another one says nothing about this",
            );
            r.finish(Ok(()))?;
            continue;
        }
        let result = match meta.rule_id {
            "validation.stack-trace" => stack_trace_leak(r, base).await,
            "validation.missing-field" => missing_field(r, base).await,
            "validation.malformed-body" => malformed_body(r, base).await,
            _ => prototype_pollution(r, base).await,
        };
        r.finish(result)?;
    }
    Ok(())
}

/// A server error with no internal detail in the body: the sign of a
/// handler that caught its own exception and answered something plain.
fn plain_server_error(reply: &Reply) -> bool {
    reply.status() >= 500 && stack_trace(reply.body()).is_none()
}

fn crashed(reply: &Reply) -> bool {
    reply.status() >= 500 && stack_trace(reply.body()).is_some()
}

/// Whether the crash is one the sandbox brought about, so that it says nothing about what was
/// sent. Noted on the check, which then cannot pass.
fn sandbox_caused(r: &mut Runner<'_>, reply: &Reply, value: &str, sent: &str) -> bool {
    let Some(why) = sandbox_failure(reply.body(), value) else {
        return false;
    };
    r.inconclusive(format!(
        "{sent} ended in an error that the sandbox seems to have caused ({why}), so it says nothing about the input; the response did include a stack trace"
    ));
    true
}

async fn stack_trace_leak(r: &mut Runner<'_>, base: &Baseline) -> Result<(), Stop> {
    if crashed(&base.reply) {
        // No value is to blame: the ordinary request does it.
        let reply = r.send(base.identity, base.spec.build()).await?;
        if crashed(&reply) {
            let description = format!(
                "The ordinary request fails with status {}, and the response includes the stack trace, repeated.",
                reply.status()
            );
            r.report(stack_trace_draft(&reply, None, description));
        } else {
            r.inconclusive("the ordinary request showed a stack trace once and not again");
        }
        return Ok(());
    }
    for input in &base.inputs {
        let value = base.spec.value(input);
        for broken in [
            format!("{value}'"),
            format!("{value}\""),
            format!("{value}\0"),
        ] {
            let reply = probe(r, base, base.spec.with(input, broken.clone())).await?;
            if !crashed(&reply) {
                continue;
            }
            let sent = format!("a payload in {} `{}`", input.place(), input.name);
            if sandbox_caused(r, &reply, &value, &sent) {
                continue;
            }
            let again = probe(r, base, base.spec.with(input, broken)).await?;
            if !crashed(&again) {
                r.inconclusive(format!(
                    "a payload in {} `{}` succeeded once and not again",
                    input.place(),
                    input.name
                ));
                continue;
            }
            let description = format!(
                "A value in the `{}` input that the handler did not expect produced an unhandled exception, and the response (status {}) included its stack trace, repeated.",
                input.name,
                reply.status()
            );
            r.report(stack_trace_draft(&reply, Some(input), description));
            return Ok(());
        }
    }
    Ok(())
}

fn stack_trace_draft(reply: &Reply, input: Option<&Input>, description: String) -> Draft {
    let mut key = vec!["validation.stack-trace".into()];
    key.extend(input.map(Input::key));
    Draft {
        rule_id: STACK_TRACE.rule_id,
        title: "Internal error details are returned to the caller".into(),
        severity: Severity::Medium,
        confidence: Confidence::High,
        cwe: "CWE-209",
        param: input.map(|i| i.name.clone()),
        key,
        description,
        recommendation: "Catch the exception, log it server-side, and answer with a generic error message and no stack trace.".into(),
        request: reply.request.clone(),
        response: reply.response.clone(),
        note: Some("Stack trace in the response body, repeated".into()),
        highlights: stack_trace(reply.body()).into_iter().collect(),
    }
}

async fn missing_field(r: &mut Runner<'_>, base: &Baseline) -> Result<(), Stop> {
    for input in &base.inputs {
        let spec = base.spec.without(input);
        let reply = probe(r, base, spec.clone()).await?;
        if !crashed(&reply) {
            continue;
        }
        let sent = format!("leaving out {} `{}`", input.place(), input.name);
        if sandbox_caused(r, &reply, &base.spec.value(input), &sent) {
            continue;
        }
        let again = probe(r, base, spec).await?;
        if !crashed(&again) {
            r.inconclusive(format!(
                "leaving out {} `{}` crashed once and not again",
                input.place(),
                input.name
            ));
            continue;
        }
        r.report(Draft {
            rule_id: MISSING_FIELD.rule_id,
            title: "A missing required input is not handled gracefully".into(),
            severity: Severity::Low,
            confidence: Confidence::High,
            cwe: "CWE-20",
            param: Some(input.name.clone()),
            key: vec!["validation.missing".into(), input.key()],
            description: format!(
                "Leaving out `{}` entirely crashes the handler instead of answering with a clear 4xx, twice.",
                input.name
            ),
            recommendation: "Check that every input the handler reads is present before using it, and answer 400 when it is not.".into(),
            request: reply.request.clone(),
            response: reply.response.clone(),
            note: Some("Unhandled exception on a missing field, repeated".into()),
            highlights: Vec::new(),
        });
        return Ok(());
    }
    Ok(())
}

async fn malformed_body(r: &mut Runner<'_>, base: &Baseline) -> Result<(), Stop> {
    // Syntactically broken JSON, then an oversized one (bounded: this is a
    // validation probe, not a flood). Both are things `express.json()`
    // itself rejects unless the handler has its own body parsing.
    let huge = json!({ "x": "a".repeat(200_000) }).to_string();
    for raw in ["{not valid json", "[1,2,", "{\"a\":}"] {
        let mut spec = base.spec.clone();
        spec.raw_body = Some(("application/json".into(), raw.to_owned()));
        let reply = r.send(base.identity, spec.build()).await?;
        if plain_server_error(&reply)
            || !crashed(&reply)
            || sandbox_caused(r, &reply, "", "a broken body")
        {
            continue;
        }
        r.report(malformed_draft(
            input_or_body(),
            &reply,
            "syntactically invalid JSON",
        ));
        return Ok(());
    }
    let mut spec = base.spec.clone();
    spec.raw_body = Some(("application/json".into(), huge));
    let reply = r.send(base.identity, spec.build()).await?;
    if crashed(&reply) && !sandbox_caused(r, &reply, "", "an oversized body") {
        r.report(malformed_draft(
            input_or_body(),
            &reply,
            "an oversized body",
        ));
    }
    Ok(())
}

fn input_or_body() -> &'static str {
    "the request body"
}

fn malformed_draft(what: &str, reply: &Reply, cause: &str) -> Draft {
    Draft {
        rule_id: MALFORMED_BODY.rule_id,
        title: MALFORMED_BODY.title.into(),
        severity: Severity::Low,
        confidence: Confidence::High,
        cwe: "CWE-20",
        param: None,
        key: vec!["validation.malformed".into()],
        description: format!(
            "{what} crashes the handler with {cause} instead of answering with a clear 4xx."
        ),
        recommendation: "Validate the parsed body's shape before using it, and let body-parser errors answer 400.".into(),
        request: reply.request.clone(),
        response: reply.response.clone(),
        note: Some(format!("Unhandled exception on {cause}")),
        highlights: Vec::new(),
    }
}

/// `__proto__` and its JSON-safe spelling. A merge that does not check the
/// key name copies this onto `Object.prototype` itself, affecting every
/// plain object in the process from then on.
async fn prototype_pollution(r: &mut Runner<'_>, base: &Baseline) -> Result<(), Stop> {
    let marker = "pcpoll";
    for body in [
        json!({ "__proto__": { "polluted": marker } }),
        json!({ "constructor": { "prototype": { "polluted": marker } } }),
    ] {
        let mut spec = base.spec.clone();
        spec.body = Some(body);
        let reply = r.send(base.identity, spec.build()).await?;
        if crashed(&reply) && !sandbox_caused(r, &reply, "", "a `__proto__` body") {
            r.report(Draft {
                rule_id: PROTO_POLLUTION.rule_id,
                title: "A crafted body crashes the handler (possible prototype pollution)".into(),
                severity: Severity::Medium,
                confidence: Confidence::Medium,
                cwe: "CWE-1321",
                param: None,
                key: vec!["validation.proto".into()],
                description: "A body naming `__proto__` or `constructor.prototype` as a key produced an unhandled exception, which a merge that copies keys without checking them often does.".into(),
                recommendation: "Reject or drop `__proto__`, `constructor` and `prototype` keys before merging a request body into any object.".into(),
                request: reply.request.clone(),
                response: reply.response.clone(),
                note: Some("Unhandled exception on a __proto__ key".into()),
                highlights: Vec::new(),
            });
            return Ok(());
        }
    }
    r.inconclusive(
        "nothing observable confirmed pollution either way; this only catches a crash, not a quietly polluted object",
    );
    Ok(())
}
