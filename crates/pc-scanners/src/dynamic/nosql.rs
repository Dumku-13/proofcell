//! NoSQL injection: a query-style database treats an object in place of a
//! plain value as an operator, not as the literal thing to match. Proof is
//! a baseline that a plain wrong value genuinely fails, turning into a
//! success once one field becomes an operator instead -- never just "the
//! operator gave 200", which a coincidentally permissive endpoint could
//! give regardless.

use super::injection::probe;
use super::request::Baseline;
use super::runner::{Draft, Meta, Runner, Stop};
use pc_core::{Confidence, ParamLocation, Severity, Suite};
use serde_json::{Value, json};

const META: Meta = Meta {
    rule_id: "nosqli.operator",
    title: "NoSQL injection",
    suite: Suite::Injection,
};

/// Operators common enough across document databases that a handler which
/// does not cast its input would obey any of them.
fn operators() -> [Value; 4] {
    [
        json!({"$ne": null}),
        json!({"$ne": ""}),
        json!({"$gt": ""}),
        json!({"$regex": ".*"}),
    ]
}

pub(crate) async fn run(r: &mut Runner<'_>, base: &Baseline) -> Result<(), Stop> {
    if matches!(base.spec.method(), "GET" | "HEAD") {
        r.skip(META, "this method has no body to carry an operator in");
        return Ok(());
    }
    if base.spec.is_form() {
        r.skip(
            META,
            "the endpoint takes an upload form, which carries only text",
        );
        return Ok(());
    }
    let has_body_input = base
        .inputs
        .iter()
        .any(|i| i.location == ParamLocation::Body);
    if !has_body_input {
        r.skip(META, "no body field found for an operator to replace");
        return Ok(());
    }
    r.begin(META);
    let result = nosql_injection(r, base).await;
    r.finish(result)
}

async fn nosql_injection(r: &mut Runner<'_>, base: &Baseline) -> Result<(), Stop> {
    let body_inputs: Vec<_> = base
        .inputs
        .iter()
        .filter(|i| i.location == ParamLocation::Body)
        .collect();
    // The baseline itself already answering as a success proves nothing
    // about whether an operator changed that -- it needs a field this
    // endpoint actually rejects a plain wrong value for.
    if base.reply.ok() {
        r.inconclusive(
            "this check only shows a refusal turning into a success, and the ordinary request already succeeds. It says nothing about searches: see the source findings for those",
        );
        return Ok(());
    }
    r.mark_exercised();
    for input in body_inputs {
        for operator in operators() {
            let reply = probe(r, base, base.spec.with(input, operator.clone())).await?;
            if !reply.ok() {
                continue;
            }
            let again = probe(r, base, base.spec.with(input, operator.clone())).await?;
            if !again.ok() {
                r.inconclusive(format!(
                    "an operator in {} `{}` succeeded once and not again",
                    input.place(),
                    input.name
                ));
                continue;
            }
            r.report(Draft {
                rule_id: META.rule_id,
                title: format!("NoSQL injection in {} parameter `{}`", input.place(), input.name),
                severity: Severity::Critical,
                confidence: Confidence::High,
                cwe: "CWE-943",
                param: Some(input.name.clone()),
                key: vec!["nosqli".into(), input.key()],
                description: format!(
                    "The `{}` field reaches a database query as whatever the caller sent: the same request that a wrong plain value gets refused for (status {}) succeeds (status {}) once that field is `{operator}` instead, twice.",
                    input.name,
                    base.reply.status(),
                    reply.status()
                ),
                recommendation: "Convert every field to the type it should be (for example String(value)) before it reaches the query, so an object can never arrive as an operator.".into(),
                request: reply.request.clone(),
                response: reply.response.clone(),
                note: Some(format!(
                    "Baseline (plain wrong value) refused with {}; the operator succeeded with {}, repeated",
                    base.reply.status(),
                    reply.status()
                )),
                highlights: Vec::new(),
            });
            return Ok(());
        }
    }
    Ok(())
}
