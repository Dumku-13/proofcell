//! Server-side template injection. The payload is a template block that
//! *names* two numbers, never their product; a template engine that lets
//! request input become part of the template text itself, not only its
//! data, evaluates it and the product appears. Plain reflection cannot
//! produce it, so (like the command-injection check) this needs no
//! reflection-detection heuristics at all.

use super::injection::probe;
use super::request::Baseline;
use super::runner::{Draft, Meta, Runner, Stop};
use pc_core::{Confidence, Severity, Suite};
use uuid::Uuid;

const META: Meta = Meta {
    rule_id: "ssti.computed",
    title: "Server-side template injection",
    suite: Suite::Injection,
};

fn computed_product() -> (u32, u32, u64) {
    let bits = Uuid::new_v4().as_u128();
    let a = 10_000 + (bits % 9_000) as u32;
    let b = 20_000 + ((bits >> 32) % 9_000) as u32;
    (a, b, u64::from(a) * u64::from(b))
}

pub(crate) async fn run(r: &mut Runner<'_>, base: &Baseline) -> Result<(), Stop> {
    r.begin(META);
    let result = if base.inputs.is_empty() {
        r.inconclusive("the endpoint has no input that analysis could find");
        Ok(())
    } else {
        template_injection(r, base).await
    };
    r.finish(result)
}

async fn template_injection(r: &mut Runner<'_>, base: &Baseline) -> Result<(), Stop> {
    let (a, b, product) = computed_product();
    let proof = product.to_string();
    // "{{A*B}}", built without fighting format!'s own brace escaping.
    let payload = ["{{", &a.to_string(), "*", &b.to_string(), "}}"].concat();
    for input in &base.inputs {
        let reply = probe(r, base, base.spec.with(input, payload.clone())).await?;
        if !reply.body().contains(&proof) {
            continue;
        }
        let again = probe(r, base, base.spec.with(input, payload.clone())).await?;
        if !again.body().contains(&proof) {
            r.inconclusive(format!(
                "a payload in {} `{}` succeeded once and not again",
                input.place(),
                input.name
            ));
            continue;
        }
        r.report(Draft {
            rule_id: META.rule_id,
            title: format!(
                "Server-side template injection in {} parameter `{}`",
                input.place(),
                input.name
            ),
            severity: Severity::Critical,
            confidence: Confidence::High,
            cwe: "CWE-1336",
            param: Some(input.name.clone()),
            key: vec!["ssti".into(), input.key()],
            description: format!(
                "The `{}` value becomes part of a rendered template: a value naming `{{{{{a}*{b}}}}}`, never its product, made the computed result {proof} appear, twice.",
                input.name
            ),
            recommendation: "Never put request input into the template text itself. Pass it only as data to a fixed, pre-written template.".into(),
            request: reply.request.clone(),
            response: reply.response.clone(),
            note: Some("computed result appeared where only the unevaluated expression was sent, repeated".into()),
            highlights: vec![proof],
        });
        return Ok(());
    }
    Ok(())
}
