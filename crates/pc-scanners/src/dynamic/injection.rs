//! Injection checks. Each proves its finding with a difference the input could
//! only cause by being interpreted: an error that a balanced quote removes, a
//! true condition that differs from a false one, a computed value, a callback.

use super::request::{Baseline, Input, Spec};
use super::response::{sql_error, without_echo};
use super::runner::{Draft, Meta, Reply, Runner, Stop};
use pc_core::{Confidence, ParamLocation, Severity, Suite};

const SQL_FIX: &str = "Use parameterised queries or the query builder's bound parameters for every value. Never build SQL by concatenating request input.";

const fn meta(rule_id: &'static str, title: &'static str) -> Meta {
    Meta {
        rule_id,
        title,
        suite: Suite::Injection,
    }
}

const SQL_ERROR: Meta = meta("sqli.error-based", "SQL injection (database errors)");
const SQL_BOOLEAN: Meta = meta("sqli.boolean", "SQL injection (true/false conditions)");

pub(crate) async fn run(r: &mut Runner<'_>, base: &Baseline) -> Result<(), Stop> {
    if base.inputs.is_empty() {
        for m in [SQL_ERROR, SQL_BOOLEAN] {
            r.begin(m);
            r.inconclusive("the endpoint has no input that analysis could find");
            r.finish(Ok(()))?;
        }
        return Ok(());
    }
    r.begin(SQL_ERROR);
    let result = sql_error_based(r, base).await;
    r.finish(result)?;

    r.begin(SQL_BOOLEAN);
    let result = sql_boolean(r, base).await;
    r.finish(result)?;
    Ok(())
}

/// Sends the baseline with one input replaced.
pub(crate) async fn probe(r: &mut Runner<'_>, base: &Baseline, spec: Spec) -> Result<Reply, Stop> {
    let reply = r.send(base.identity, spec.build()).await?;
    if let Some(input) = spec.changed {
        r.probed(input, &reply);
    }
    Ok(reply)
}

fn sql_draft(
    input: &Input,
    reply: &Reply,
    rule_id: &'static str,
    proof: String,
    highlight: &str,
) -> Draft {
    let highlights = if highlight.is_empty() {
        Vec::new()
    } else {
        vec![highlight.to_owned()]
    };
    Draft {
        rule_id,
        title: format!(
            "SQL injection in {} parameter `{}`",
            input.place(),
            input.name
        ),
        severity: Severity::Critical,
        confidence: Confidence::High,
        cwe: "CWE-89",
        param: Some(input.name.clone()),
        key: vec!["sqli".into(), input.key()],
        description: format!(
            "The `{}` value becomes part of a SQL statement, so a caller can change what the query does and read or modify data it should not.",
            input.name
        ),
        recommendation: SQL_FIX.into(),
        request: reply.request.clone(),
        response: reply.response.clone(),
        note: Some(proof),
        highlights,
    }
}

fn database_error(reply: &Reply) -> Option<(String, bool)> {
    if let Some(found) = sql_error(reply.body()) {
        return Some((found.to_owned(), true));
    }
    let logs = reply.logs.join("\n");
    sql_error(&logs)
        .filter(|_| reply.status() >= 500)
        .map(|found| (found.to_owned(), false))
}

/// A lone quote breaks the statement and a doubled one repairs it.
async fn sql_error_based(r: &mut Runner<'_>, base: &Baseline) -> Result<(), Stop> {
    if database_error(&base.reply).is_some() {
        r.inconclusive("the baseline request already fails with a database error");
        return Ok(());
    }
    for input in &base.inputs {
        let value = base.spec.value(input);
        for quote in ["'", "\"", "`"] {
            let broken = format!("{value}{quote}");
            let reply = probe(r, base, base.spec.with(input, broken)).await?;
            let Some((error, in_body)) = database_error(&reply) else {
                continue;
            };
            let repaired = format!("{value}{quote}{quote}");
            let control = probe(r, base, base.spec.with(input, repaired)).await?;
            if database_error(&control).is_some() {
                // Both fail, so the quote is not what breaks it.
                continue;
            }
            let again = probe(r, base, base.spec.with(input, format!("{value}{quote}"))).await?;
            if database_error(&again).is_none() {
                r.inconclusive(format!(
                    "a payload in {} `{}` succeeded once and not again",
                    input.place(),
                    input.name
                ));
                continue;
            }
            let place = if in_body {
                "response"
            } else {
                "application log"
            };
            let mut draft = sql_draft(
                input,
                &reply,
                SQL_ERROR.rule_id,
                format!(
                    "A single {quote} produced the database error `{error}` in the {place}, twice; a doubled {quote}{quote} did not."
                ),
                if in_body { &error } else { "" },
            );
            if !in_body {
                draft.confidence = Confidence::Medium;
            }
            r.report(draft);
            break;
        }
    }
    Ok(())
}

/// Ways to close whatever the value sits in before adding a condition.
const CONTEXTS: [&str; 7] = ["'", "%'", "", "')", "%')", "\"", ")"];

fn condition(value: &str, context: &str, holds: bool) -> String {
    let right = if holds { 7351 } else { 7352 };
    format!("{value}{context} AND 7351={right} -- ")
}

/// Same status and same body, once both bodies have had both inputs removed.
/// Removing both from both keeps data that merely contains a short value equal.
fn same_answer(a: &Reply, a_sent: &str, b: &Reply, b_sent: &str) -> bool {
    let (long, short) = if a_sent.len() >= b_sent.len() {
        (a_sent, b_sent)
    } else {
        (b_sent, a_sent)
    };
    let strip = |body: &str| without_echo(&without_echo(body, long), short);
    a.status() == b.status() && strip(a.body()) == strip(b.body())
}

/// A true condition answers like the original request, a false one does not.
async fn sql_boolean(r: &mut Runner<'_>, base: &Baseline) -> Result<(), Stop> {
    if let Some(reason) = base.unusable() {
        r.inconclusive(reason);
        return Ok(());
    }
    if !base.stable {
        r.inconclusive("the endpoint answers identical requests differently");
        return Ok(());
    }
    for input in &base.inputs {
        let value = base.spec.value(input);
        for context in CONTEXTS {
            let yes = condition(&value, context, true);
            let true_reply = probe(r, base, base.spec.with(input, yes.clone())).await?;
            if !same_answer(&true_reply, &yes, &base.reply, &value) {
                continue;
            }
            let no = condition(&value, context, false);
            let false_reply = probe(r, base, base.spec.with(input, no.clone())).await?;
            if false_reply.response.is_none() || same_answer(&false_reply, &no, &true_reply, &yes) {
                continue;
            }
            // Repeat both before believing a difference.
            let true_again = probe(r, base, base.spec.with(input, yes.clone())).await?;
            let false_again = probe(r, base, base.spec.with(input, no.clone())).await?;
            if !same_answer(&true_again, &yes, &true_reply, &yes)
                || !same_answer(&false_again, &no, &false_reply, &no)
            {
                r.inconclusive(format!(
                    "a payload in {} `{}` succeeded once and not again",
                    input.place(),
                    input.name
                ));
                continue;
            }
            r.report(sql_draft(
                input,
                &true_reply,
                SQL_BOOLEAN.rule_id,
                format!(
                    "`{yes}` answered like the original request and `{no}` did not (status {} with a different body), both repeated.",
                    false_reply.status()
                ),
                "",
            ));
            break;
        }
        if input.location == ParamLocation::Path && r.has_rule_prefix("sqli") {
            break;
        }
    }
    Ok(())
}
