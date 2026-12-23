//! Input validation: a handler should answer a bad request on its own terms,
//! not by crashing, leaking its internals, or trusting something it never
//! checked. Each check proves itself with a response an input-checked
//! handler could never give: a stack trace, a crash left unhandled, a
//! polluted prototype.

use super::injection::probe;
use super::request::Baseline;
use super::response::stack_trace;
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

const STACK_TRACE: Meta = meta(
    "validation.stack-trace",
    "Internal error details are returned to the caller",
);
const MISSING_FIELD: Meta = meta(
    "validation.missing-field",
    "A missing required input is not handled gracefully",
);
const MALFORMED_BODY: Meta = meta(
    "validation.malformed-body",
    "A malformed request body is not handled gracefully",
);
const PROTO_POLLUTION: Meta = meta(
    "validation.prototype-pollution",
    "A crafted body can pollute Object.prototype",
);

pub(crate) async fn run(r: &mut Runner<'_>, base: &Baseline) -> Result<(), Stop> {
    for meta in [STACK_TRACE, MISSING_FIELD, MALFORMED_BODY, PROTO_POLLUTION] {
        r.begin(meta);
        let result = if base.inputs.is_empty() && meta.rule_id != "validation.malformed-body" {
            r.inconclusive("the endpoint has no input that analysis could find");
            Ok(())
        } else {
            match meta.rule_id {
                "validation.stack-trace" => stack_trace_leak(r, base).await,
                "validation.missing-field" => missing_field(r, base).await,
                "validation.malformed-body" => malformed_body(r, base).await,
                _ => prototype_pollution(r, base).await,
            }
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

async fn stack_trace_leak(r: &mut Runner<'_>, base: &Baseline) -> Result<(), Stop> {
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
            let again = probe(r, base, base.spec.with(input, broken)).await?;
            if !crashed(&again) {
                r.inconclusive(format!(
                    "a payload in {} `{}` succeeded once and not again",
                    input.place(),
                    input.name
                ));
                continue;
            }
            let trace = stack_trace(reply.body()).unwrap_or_default();
            r.report(Draft {
                rule_id: STACK_TRACE.rule_id,
                title: STACK_TRACE.title.into(),
                severity: Severity::Medium,
                confidence: Confidence::High,
                cwe: "CWE-209",
                param: Some(input.name.clone()),
                key: vec!["validation.stack-trace".into(), input.key()],
                description: format!(
                    "A value in the `{}` input that the handler did not expect produced an unhandled exception, and the response (status {}) included its stack trace, repeated.",
                    input.name,
                    reply.status()
                ),
                recommendation: "Catch the exception, log it server-side, and answer with a generic error message and no stack trace.".into(),
                request: reply.request.clone(),
                response: reply.response.clone(),
                note: Some("stack trace in the response body, repeated".into()),
                highlights: vec![trace],
            });
            return Ok(());
        }
    }
    Ok(())
}

async fn missing_field(r: &mut Runner<'_>, base: &Baseline) -> Result<(), Stop> {
    for input in &base.inputs {
        let spec = base.spec.without(input);
        let reply = probe(r, base, spec.clone()).await?;
        if !crashed(&reply) {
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
            title: MISSING_FIELD.title.into(),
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
            note: Some("unhandled exception on a missing field, repeated".into()),
            highlights: Vec::new(),
        });
        return Ok(());
    }
    Ok(())
}

async fn malformed_body(r: &mut Runner<'_>, base: &Baseline) -> Result<(), Stop> {
    if base.spec.method() == "GET" || base.spec.method() == "HEAD" {
        r.inconclusive("this method has no body to send one in");
        return Ok(());
    }
    // Syntactically broken JSON, then an oversized one (bounded: this is a
    // validation probe, not a flood). Both are things `express.json()`
    // itself rejects unless the handler has its own body parsing.
    let huge = json!({ "x": "a".repeat(200_000) }).to_string();
    for raw in ["{not valid json", "[1,2,", "{\"a\":}"] {
        let mut spec = base.spec.clone();
        spec.raw_body = Some(("application/json".into(), raw.to_owned()));
        let reply = r.send(base.identity, spec.build()).await?;
        if plain_server_error(&reply) || !crashed(&reply) {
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
    if crashed(&reply) {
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
        note: Some(format!("unhandled exception on {cause}")),
        highlights: Vec::new(),
    }
}

/// `__proto__` and its JSON-safe spelling. A merge that does not check the
/// key name copies this onto `Object.prototype` itself, affecting every
/// plain object in the process from then on.
async fn prototype_pollution(r: &mut Runner<'_>, base: &Baseline) -> Result<(), Stop> {
    if base.spec.method() == "GET" || base.spec.method() == "HEAD" {
        r.inconclusive("this method has no body to carry a payload in");
        return Ok(());
    }
    let marker = "pcpoll";
    for body in [
        json!({ "__proto__": { "polluted": marker } }),
        json!({ "constructor": { "prototype": { "polluted": marker } } }),
    ] {
        let mut spec = base.spec.clone();
        spec.body = Some(body);
        let reply = r.send(base.identity, spec.build()).await?;
        if crashed(&reply) {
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
                note: Some("unhandled exception on a __proto__ key".into()),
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
