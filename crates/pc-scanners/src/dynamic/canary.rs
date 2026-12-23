//! Secrets planted only in the sandbox, watched for across every request the
//! whole session sends: [`Runner::watch`] already does the matching as each
//! response, log line and callback comes in, so this only has to turn what
//! it found into findings, once, at the end.

use super::request::Baseline;
use super::runner::{Channel, Draft, Meta, Runner, Stop};
use pc_core::{CanaryKind, Confidence, Severity, Suite};

const META: Meta = Meta {
    rule_id: "canary.leak",
    title: "A planted secret left the sandbox",
    suite: Suite::Canary,
};

pub(crate) async fn run(r: &mut Runner<'_>, base: &Baseline) -> Result<(), Stop> {
    r.begin(META);
    if r.canaries.is_empty() {
        r.inconclusive("the sandbox planted no canaries for this run to watch");
        return r.finish(Ok(()));
    }
    // A leak found below still fails the check regardless of this: a leak
    // is a leak whether or not the baseline happened to succeed. This only
    // changes what "nothing was found" means -- inconclusive, not passed,
    // when there was never a good baseline (or any real answer at all) to
    // say that nothing leaked.
    if let Some(reason) = base.unusable() {
        r.inconclusive(reason);
    } else if !r.answered_any() {
        r.inconclusive(
            "every request in this session was turned away, so nothing could have been observed",
        );
    } else {
        r.mark_exercised();
    }
    let mut already_explained = 0;
    for leak in r.leaks.clone() {
        if r.canary_is_accounted_for(&leak.canary.value, leak.channel) {
            // A more specific check (path traversal, say) already reported
            // this exact value showing up on this exact channel, with
            // better evidence and a more useful fix. Reporting it again
            // here would be the same root cause under a second rule id --
            // but the same value leaking through a *different* channel is
            // still new information and is still reported below.
            already_explained += 1;
            continue;
        }
        let (what, cwe) = match leak.canary.kind {
            CanaryKind::Env => ("a secret environment variable", "CWE-200"),
            CanaryKind::File => ("a file outside the application's own data", "CWE-200"),
        };
        let channel = match leak.channel {
            Channel::Response => "the response",
            Channel::Logs => "the application log",
            Channel::Callback => "a request the application made to the callback listener",
        };
        r.report(Draft {
            rule_id: META.rule_id,
            title: format!("{what} leaked"),
            severity: Severity::Critical,
            confidence: Confidence::High,
            cwe,
            param: None,
            key: vec![
                "canary".into(),
                leak.canary.location.clone(),
                format!("{:?}", leak.channel),
            ],
            description: format!(
                "A value planted only at `{}`, nowhere else, showed up in {channel}. Nothing else could have produced it, so the application exposed it.",
                leak.canary.location
            ),
            recommendation: "Trace what in the handler reads or logs this value and remove it from what is returned, logged or sent onward.".into(),
            request: leak.request,
            response: leak.response,
            note: Some(format!("seen in {channel}")),
            highlights: vec![leak.canary.value],
        });
    }
    if already_explained > 0 {
        r.note(format!(
            "{already_explained} leak(s) seen are already reported by a more specific finding"
        ));
    }
    r.finish(Ok(()))
}
