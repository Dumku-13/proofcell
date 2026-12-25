//! Judging a replayed request: the finding's own stored request, sent again
//! to a *fresh* sandbox. A fresh sandbox has its own canary values and
//! callback tokens, so a leak must be recognised by what kind of thing
//! showed up, never by matching the old value verbatim -- that would always
//! look gone just because the sandbox changed underneath it, not because
//! the application was fixed.

use crate::dynamic::{redirects_to_our_host, sql_error, stack_trace};
use pc_core::{Finding, HttpResponse};

fn ok(status: u16) -> bool {
    (200..300).contains(&status)
}

/// An answer that may only mean the request never reached the code: no sign-in, a rate
/// limit, or being sent to sign in.
fn turned_away(response: &HttpResponse) -> bool {
    matches!(response.status, 401 | 403 | 429)
        || location(response).to_ascii_lowercase().contains("login")
}

fn location(response: &HttpResponse) -> &str {
    response.headers.get("location").map_or("", String::as_str)
}

/// The proof is there; or the app answered without it; or it never got that far.
fn still(proof: bool, response: &HttpResponse) -> Option<bool> {
    if proof {
        Some(true)
    } else {
        (!turned_away(response)).then_some(false)
    }
}

/// Every highlight is present, and was present in the finding's own stored
/// evidence too -- never trusting `highlights` alone, in case a detector
/// ever records one that did not actually come from the response body (a
/// log line, say), which replay has no way to look at.
fn highlights_in(finding: &Finding, body: &str) -> Option<bool> {
    let stored = finding.evidence.response.as_ref()?;
    if finding.evidence.highlights.is_empty()
        || !finding
            .evidence
            .highlights
            .iter()
            .all(|h| stored.body.contains(h))
    {
        return None;
    }
    Some(finding.evidence.highlights.iter().all(|h| body.contains(h)))
}

/// Does this response to the finding's own request still show the problem?
/// `None` when a single response cannot settle it either way.
///
/// A server error may only mean that the sandbox broke, so it can show that the
/// problem is still there but never that it is gone.
pub fn reproduces(finding: &Finding, response: &HttpResponse) -> Option<bool> {
    let verdict = judge(finding, response);
    if response.status >= 500 && verdict != Some(true) {
        return None;
    }
    verdict
}

fn judge(finding: &Finding, response: &HttpResponse) -> Option<bool> {
    match finding.rule_id.as_str() {
        // A planted value proves a leak only against the sandbox it was
        // planted in; a fresh one has a different value, so a single
        // response here can never settle it.
        r if r.starts_with("canary") => None,
        // An inherently differential check (true answers like the original,
        // false does not): one reply cannot redo that comparison.
        "sqli.boolean" => None,
        "sqli.error-based" => {
            // highlights is only ever set when the original proof was the
            // error text in the *response body* (not the application log);
            // when it is empty this detector has nothing to re-check here.
            if finding.evidence.highlights.is_empty() {
                None
            } else {
                still(sql_error(&response.body).is_some(), response)
            }
        }
        // The request (and so the computed arithmetic / exact payload) is
        // sent exactly as stored, so the *old* proof reappearing is still
        // valid evidence: unlike a canary, this does not depend on a fresh
        // per-sandbox secret -- provided the original proof was itself in
        // the response body, which highlights_in confirms independently.
        r if r.starts_with("cmdi") || r.starts_with("xss") || r == "ssti.computed" => {
            still(highlights_in(finding, &response.body)?, response)
        }
        "redirect.open" => {
            let redirected = matches!(response.status, 301 | 302 | 303 | 307 | 308)
                && redirects_to_our_host(location(response));
            still(redirected, response)
        }
        // The proof is in a header of the response, not in its body.
        "header.injection" => {
            let proof = &finding.evidence.highlights;
            let has_it = |value: &String| proof.iter().all(|h| value.contains(h));
            if proof.is_empty() {
                None
            } else {
                still(response.headers.values().any(has_it), response)
            }
        }
        r if r.starts_with("path") => {
            // The planted file's *content* differs in a fresh sandbox (the
            // same shape of proof as "canary"), but a fix usually also
            // changes the status (a rejected or not-found traversal, where
            // the original request succeeded) -- gone is provable, found is
            // not, from this alone.
            let before = finding.evidence.response.as_ref().map(|r| r.status);
            match before {
                // 422 is how FastAPI refuses an input that does not fit.
                Some(before) if ok(before) && matches!(response.status, 401 | 403 | 404 | 422) => {
                    Some(false)
                }
                _ => None,
            }
        }
        // The status this specific check expects when it is fixed: hidden
        // (404) for an ownership check, forbidden for a role or credential
        // one. Note the real limit here: this reply alone cannot tell a
        // genuine fix from the whole app answering every request with this
        // same status for an unrelated reason (down, misconfigured); that
        // would need a control request in the same sandbox, which this
        // function has no way to send.
        rule @ ("authz.idor"
        | "authz.role-bypass"
        | "auth.missing"
        | "auth.invalid-credentials") => {
            let before_ok = finding
                .evidence
                .response
                .as_ref()
                .is_some_and(|r| ok(r.status));
            let refused = if rule == "authz.idor" {
                response.status == 404
            } else {
                matches!(response.status, 401 | 403)
            };
            if !before_ok {
                None
            } else if refused {
                Some(false)
            } else if ok(response.status) {
                Some(true)
            } else {
                None
            }
        }
        "validation.stack-trace" => still(stack_trace(&response.body).is_some(), response),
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

    /// `before_body` is what the *original* evidence response contained: every
    /// highlight must be in there too, or `highlights_in` treats the finding
    /// as not having real body evidence to replay-check at all.
    fn finding(
        rule_id: &str,
        before_status: Option<u16>,
        before_body: &str,
        highlights: &[&str],
    ) -> Finding {
        Finding {
            id: Uuid::new_v4(),
            project_id: Uuid::new_v4(),
            session_id: None,
            source: FindingSource::Dynamic,
            tool: None,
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
                    body: before_body.into(),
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

    fn with_header(status: u16, name: &str, value: &str) -> HttpResponse {
        HttpResponse {
            status,
            headers: [(name.to_owned(), value.to_owned())].into(),
            ..Default::default()
        }
    }

    #[test]
    fn a_redirect_is_there_gone_or_cannot_be_told() {
        let found = finding("redirect.open", Some(302), "", &[]);
        let to = |location: &str| reproduces(&found, &with_header(302, "location", location));
        let foreign = "//pc-redirect.invalid/x";
        assert_eq!(to(foreign), Some(true));
        assert_eq!(to("/home"), Some(false));
        assert_eq!(
            reproduces(&found, &response(400, "unknown target")),
            Some(false)
        );
        assert_eq!(to("/login?next=x"), None);
        assert_eq!(reproduces(&found, &response(401, "sign in")), None);
        assert_eq!(reproduces(&found, &response(500, "oops")), None);
    }

    #[test]
    fn an_injected_header_is_there_gone_or_cannot_be_told() {
        let found = finding("header.injection", Some(200), "", &["; pchdr1=1"]);
        let cookie = |value| reproduces(&found, &with_header(200, "set-cookie", value));
        assert_eq!(cookie("theme=a; pchdr1=1; Path=/"), Some(true));
        assert_eq!(cookie("theme=a%3B%20pchdr1%3D1; Path=/"), Some(false));
        assert_eq!(reproduces(&found, &response(401, "sign in")), None);
    }

    #[test]
    fn a_computed_template_result_is_there_gone_or_cannot_be_told() {
        let found = finding("ssti.computed", Some(200), "total 391", &["391"]);
        assert_eq!(reproduces(&found, &response(200, "total 391")), Some(true));
        assert_eq!(
            reproduces(&found, &response(200, "total {{17*23}}")),
            Some(false)
        );
        assert_eq!(reproduces(&found, &response(401, "sign in")), None);
        assert_eq!(reproduces(&found, &response(502, "oops")), None);
    }

    #[test]
    fn idor_before_and_after_a_fix() {
        let found = finding("authz.idor", Some(200), "{}", &[]);
        assert_eq!(reproduces(&found, &response(200, "{}")), Some(true));
        assert_eq!(reproduces(&found, &response(404, "not found")), Some(false));
        // Not the 404 this specific check expects a fix to give: unsettled,
        // not assumed fixed just because it is some other refusal.
        assert_eq!(reproduces(&found, &response(403, "forbidden")), None);
        assert_eq!(reproduces(&found, &response(500, "oops")), None);
    }

    #[test]
    fn role_bypass_expects_403_not_404() {
        let found = finding("authz.role-bypass", Some(200), "{}", &[]);
        assert_eq!(reproduces(&found, &response(403, "forbidden")), Some(false));
        assert_eq!(reproduces(&found, &response(404, "not found")), None);
    }

    #[test]
    fn sql_boolean_can_never_be_settled_by_one_reply() {
        let found = finding("sqli.boolean", Some(200), "{}", &[]);
        assert_eq!(reproduces(&found, &response(200, "{}")), None);
        assert_eq!(reproduces(&found, &response(500, "oops")), None);
    }

    #[test]
    fn sql_error_based_needs_the_original_proof_to_have_been_in_the_body() {
        let in_body = finding(
            "sqli.error-based",
            Some(200),
            "unrecognized token near '",
            &["unrecognized token"],
        );
        assert_eq!(
            reproduces(&in_body, &response(200, "unrecognized token: near x")),
            Some(true)
        );
        assert_eq!(reproduces(&in_body, &response(200, "fine")), Some(false));
        // The original proof came from the application log, not this body
        // (no highlights recorded): a replay response alone cannot re-check it.
        let log_based = finding("sqli.error-based", Some(500), "internal error", &[]);
        assert_eq!(reproduces(&log_based, &response(200, "fine")), None);
    }

    #[test]
    fn a_server_error_can_show_a_problem_but_never_clear_it() {
        let trace = "TypeError: x\n    at run (/app/server.js:3:9)";
        let found = finding("validation.stack-trace", Some(500), trace, &[]);
        assert_eq!(reproduces(&found, &response(500, trace)), Some(true));
        assert_eq!(reproduces(&found, &response(500, "oops")), None);
        assert_eq!(reproduces(&found, &response(200, "fine")), Some(false));
        assert_eq!(reproduces(&found, &response(401, "sign in")), None);

        let found = finding(
            "sqli.error-based",
            Some(500),
            "unrecognized token near '",
            &["unrecognized token"],
        );
        let error = "unrecognized token: near x";
        assert_eq!(reproduces(&found, &response(500, error)), Some(true));
        assert_eq!(reproduces(&found, &response(500, "oops")), None);
        assert_eq!(reproduces(&found, &response(200, "fine")), Some(false));
        assert_eq!(reproduces(&found, &response(401, "sign in")), None);
    }

    #[test]
    fn canary_leak_is_never_settled_by_one_response() {
        let found = finding("canary.leak", Some(200), "", &["old-canary-value"]);
        // Even a response containing the *old* value proves nothing about a
        // fresh sandbox's own, different, value.
        assert_eq!(reproduces(&found, &response(200, "old-canary-value")), None);
        assert_eq!(reproduces(&found, &response(200, "")), None);
    }

    #[test]
    fn command_injection_reproduces_by_the_stored_computed_result() {
        let found = finding(
            "cmdi.marker",
            Some(200),
            "pinging\n123456789\n",
            &["123456789"],
        );
        assert_eq!(
            reproduces(&found, &response(200, "pinging\n123456789\n")),
            Some(true)
        );
        assert_eq!(reproduces(&found, &response(200, "failed")), Some(false));
    }

    #[test]
    fn command_injection_with_no_body_evidence_is_unsettled() {
        // A log-only proof (extras.rs never records a highlight for one):
        // nothing in the stored evidence body to re-check here.
        let found = finding("cmdi.marker", Some(200), "pinging ok", &[]);
        assert_eq!(reproduces(&found, &response(200, "pinging ok")), None);
    }

    #[test]
    fn path_traversal_gone_is_provable_found_is_not() {
        let found = finding(
            "path.traversal",
            Some(200),
            "old-file-content",
            &["old-file-content"],
        );
        assert_eq!(reproduces(&found, &response(404, "not found")), Some(false));
        assert_eq!(reproduces(&found, &response(422, "not valid")), Some(false));
        // Still 200, but the content is a fresh sandbox's own canary: unsettled.
        assert_eq!(reproduces(&found, &response(200, "new-file-content")), None);
    }
}
