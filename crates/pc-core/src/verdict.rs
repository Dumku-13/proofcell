//! When may a problem that did not show up again be called fixed?

use crate::model::{CheckOutcome, CheckResult, Finding, FindingSource, Suite};

fn covers(rule: &str, prefix: &str) -> bool {
    rule.strip_prefix(prefix)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

/// Checks that look for the same weakness in different ways share the first part of
/// their id. The access checks do not: each looks for a weakness of its own.
fn same_weakness(a: &str, b: &str) -> bool {
    let family = |id: &str| id.split('.').next().unwrap_or_default().to_owned();
    let (a, b) = (family(a), family(b));
    a == b && !["auth", "authz", "access"].contains(&a.as_str())
}

impl Finding {
    /// Whether a later run in which this finding is absent proves that it is gone.
    /// `before` are the suites of the run that found it; `after` and `checks` belong to the
    /// later run, which must have completed. When in doubt the answer is no.
    pub fn proven_gone(&self, before: &[Suite], after: &[Suite], checks: &[CheckResult]) -> bool {
        use CheckOutcome::{Failed, Inconclusive, Passed};
        match self.source {
            // Source analysis reads everything again whatever else it finds, unless it had
            // to leave files out.
            FindingSource::Static => {
                let mut own = checks
                    .iter()
                    .filter(|c| c.suite == Suite::Static)
                    .peekable();
                own.peek().is_some() && own.all(|c| matches!(c.outcome, Passed | Failed))
            }
            FindingSource::Dynamic => {
                let passed = |id: &str| {
                    checks
                        .iter()
                        .any(|c| c.outcome == Passed && c.rule_id == id)
                };
                let vouched = checks
                    .iter()
                    .any(|c| c.outcome == Passed && covers(&self.rule_id, &c.rule_id));
                let doubted = checks
                    .iter()
                    .any(|c| c.outcome == Inconclusive && same_weakness(&c.rule_id, &self.rule_id));
                // Any request can make an app leak, so all of them must have been sent again.
                let resent = !covers(&self.rule_id, "canary")
                    || (before.iter().all(|s| after.contains(s)) && passed("baseline"));
                vouched && !doubted && resent
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Confidence, Evidence, Severity};
    use uuid::Uuid;

    fn finding(source: FindingSource, rule: &str) -> Finding {
        Finding {
            id: Uuid::nil(),
            project_id: Uuid::nil(),
            session_id: None,
            source,
            rule_id: rule.into(),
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
            evidence: Evidence::default(),
            recommendation: String::new(),
        }
    }

    fn checks(list: &[(&str, CheckOutcome)]) -> Vec<CheckResult> {
        list.iter()
            .map(|(rule, outcome)| CheckResult {
                rule_id: (*rule).into(),
                title: String::new(),
                suite: if rule.starts_with("static") {
                    Suite::Static
                } else {
                    Suite::Injection
                },
                outcome: *outcome,
                requests: 1,
                note: None,
            })
            .collect()
    }

    use CheckOutcome::{Failed, Inconclusive, Passed, Skipped};
    const ALL: &[Suite] = &Suite::ALL;

    #[test]
    fn only_the_check_that_found_it_can_clear_it() {
        let f = finding(FindingSource::Dynamic, "sqli.error-based");
        let gone = |list: &[_]| f.proven_gone(ALL, ALL, &checks(list));
        assert!(gone(&[("sqli.error-based", Passed)]));
        assert!(gone(&[("sqli", Passed)]), "a check may cover several rules");
        assert!(gone(&[
            ("sqli.error-based", Passed),
            ("sqli.boolean", Skipped)
        ]));
        assert!(!gone(&[]), "not tested again");
        assert!(!gone(&[("xss.reflected", Passed)]));
        assert!(!gone(&[("sqli.error-based", Inconclusive)]));
        assert!(!gone(&[("sqli.error", Passed)]), "not a dotted prefix");
        // Hiding the error message is not a fix.
        assert!(!gone(&[
            ("sqli.error-based", Passed),
            ("sqli.boolean", Inconclusive)
        ]));
    }

    #[test]
    fn access_checks_stand_alone() {
        let f = finding(FindingSource::Dynamic, "authz.idor");
        let list = checks(&[("authz.idor", Passed), ("authz.role-bypass", Inconclusive)]);
        assert!(f.proven_gone(ALL, ALL, &list));
    }

    #[test]
    fn a_leak_needs_the_same_requests_again() {
        let f = finding(FindingSource::Dynamic, "canary.leak");
        let list = checks(&[("baseline", Passed), ("canary.leak", Passed)]);
        let before = &[Suite::Injection, Suite::Canary];
        assert!(f.proven_gone(before, ALL, &list));
        assert!(!f.proven_gone(before, &[Suite::Canary], &list));
        assert!(
            !f.proven_gone(before, ALL, &list[1..]),
            "the app never answered normally"
        );
    }

    #[test]
    fn source_findings_need_full_coverage() {
        let f = finding(FindingSource::Static, "static.sqli");
        let gone = |list: &[_]| f.proven_gone(ALL, ALL, &checks(list));
        assert!(gone(&[("static", Passed)]));
        assert!(
            gone(&[("static", Failed)]),
            "another problem was found, this one was not"
        );
        assert!(!gone(&[
            ("static", Passed),
            ("static.coverage", Inconclusive)
        ]));
        assert!(!gone(&[("sqli", Passed)]));
    }
}
