//! Judging a replayed request: the finding's own stored request, sent again
//! to a *fresh* sandbox. A fresh sandbox has its own canary values and
//! callback tokens, so a leak must be recognised by what kind of thing
//! showed up, never by matching the old value verbatim -- that would always
//! look gone just because the sandbox changed underneath it, not because
//! the application was fixed.

use crate::dynamic::{sql_error, stack_trace};
use pc_core::{Finding, HttpResponse};

fn refused(status: u16) -> bool {
    matches!(status, 401 | 403 | 404)
}

fn ok(status: u16) -> bool {
    (200..300).contains(&status)
}

/// Does this response to the finding's own request still show the problem?
/// `None` when a single response cannot settle it either way.
pub fn reproduces(finding: &Finding, response: &HttpResponse) -> Option<bool> {
    // A server error unrelated to the finding itself (the sandbox still
    // starting, say) proves nothing about whether the flaw is still there.
    if response.status >= 500 {
        return None;
    }
    let family = finding.rule_id.split('.').next().unwrap_or("");
    match family {
        // A planted value proves a leak only against the sandbox it was
        // planted in; a fresh one has a different value, so a single
        // response here can never settle it.
        "canary" => None,
        "sqli" => Some(sql_error(&response.body).is_some()),
        // The request (and so the computed arithmetic / canary file path /
        // payload) is sent exactly as stored, so the *old* proof reappearing
        // is still valid evidence: these do not depend on a fresh secret.
        "cmdi" | "xss" => Some(
            !finding.evidence.highlights.is_empty()
                && finding
                    .evidence
                    .highlights
                    .iter()
                    .all(|h| response.body.contains(h)),
        ),
        "path" => {
            // The planted file's *content* differs in a fresh sandbox (the
            // same shape of proof as "canary"), but a fix usually also
            // changes the status (a rejected or not-found traversal, where
            // the original request succeeded) -- gone is provable, found is
            // not, from this alone.
            let before = finding.evidence.response.as_ref().map(|r| r.status);
            match before {
                Some(before) if ok(before) && refused(response.status) => Some(false),
                _ => None,
            }
        }
        "auth" | "authz" => {
            let before_ok = finding
                .evidence
                .response
                .as_ref()
                .is_some_and(|r| ok(r.status));
            if refused(response.status) {
                Some(false)
            } else if before_ok && ok(response.status) {
                Some(true)
            } else {
                None
            }
        }
        "validation" if finding.rule_id == "validation.stack-trace" => {
            Some(stack_trace(&response.body).is_some())
        }
        // Everything else (the rest of validation, and every static
        // finding, which this does not re-run against a live request at
        // all) is not something one response can settle.
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pc_core::{Confidence, Evidence, FindingSource, Severity};
    use uuid::Uuid;

    fn finding(rule_id: &str, before_status: Option<u16>, highlights: &[&str]) -> Finding {
        Finding {
            id: Uuid::new_v4(),
            project_id: Uuid::new_v4(),
            session_id: None,
            source: FindingSource::Dynamic,
            rule_id: rule_id.into(),
            title: String::new(),
            severity: Severity::High,
            confidence: Confidence::High,
            cwe: String::new(),
            file: None,
            line: None,
            endpoint_id: None,
            param: None,
            fingerprint: String::new(),
            description: String::new(),
            evidence: Evidence {
                response: before_status.map(|status| HttpResponse {
                    status,
                    ..Default::default()
                }),
                highlights: highlights.iter().map(|s| (*s).to_owned()).collect(),
                ..Default::default()
            },
            recommendation: String::new(),
        }
    }

    fn response(status: u16, body: &str) -> HttpResponse {
        HttpResponse {
            status,
            body: body.into(),
            ..Default::default()
        }
    }

    #[test]
    fn idor_before_and_after_a_fix() {
        let found = finding("authz.idor", Some(200), &[]);
        assert_eq!(reproduces(&found, &response(200, "{}")), Some(true));
        assert_eq!(reproduces(&found, &response(404, "not found")), Some(false));
        assert_eq!(reproduces(&found, &response(500, "oops")), None);
    }

    #[test]
    fn canary_leak_is_never_settled_by_one_response() {
        let found = finding("canary.leak", Some(200), &["old-canary-value"]);
        // Even a response containing the *old* value proves nothing about a
        // fresh sandbox's own, different, value.
        assert_eq!(reproduces(&found, &response(200, "old-canary-value")), None);
        assert_eq!(reproduces(&found, &response(200, "")), None);
    }

    #[test]
    fn command_injection_reproduces_by_the_stored_computed_result() {
        let found = finding("cmdi.marker", Some(200), &["123456789"]);
        assert_eq!(
            reproduces(&found, &response(200, "pinging\n123456789\n")),
            Some(true)
        );
        assert_eq!(reproduces(&found, &response(200, "failed")), Some(false));
    }

    #[test]
    fn path_traversal_gone_is_provable_found_is_not() {
        let found = finding("path.traversal", Some(200), &["old-file-content"]);
        assert_eq!(reproduces(&found, &response(404, "not found")), Some(false));
        // Still 200, but the content is a fresh sandbox's own canary: unsettled.
        assert_eq!(reproduces(&found, &response(200, "new-file-content")), None);
    }
}
