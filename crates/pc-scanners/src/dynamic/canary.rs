//! Secrets planted only in the sandbox, watched for across every request the
//! whole session sends: [`Runner::watch`] already does the matching as each
//! response, log line and callback comes in, so this only has to turn what
//! it found into findings, once, at the end.

use super::runner::{Channel, Draft, Meta, Runner, Stop};
use pc_core::{CanaryKind, Confidence, Severity, Suite};

const META: Meta = Meta {
    rule_id: "canary.leak",
    title: "A planted secret left the sandbox",
    suite: Suite::Canary,
};

pub(crate) async fn run(r: &mut Runner<'_>) -> Result<(), Stop> {
    r.begin(META);
    if r.canaries.is_empty() {
        r.inconclusive("the sandbox planted no canaries for this run to watch");
        return r.finish(Ok(()));
    }
    r.mark_exercised();
    for leak in r.leaks.clone() {
        if r.canary_is_accounted_for(&leak.canary.value) {
            // A more specific check (path traversal, say) already reported
            // this exact value showing up, with better evidence and a more
            // useful fix. Reporting it again here would be the same root
            // cause under a second rule id.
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
    r.finish(Ok(()))
}
