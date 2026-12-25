//! When may a problem that did not show up again be called fixed?

use crate::model::{CheckOutcome, CheckResult, Finding, FindingSource, Suite};

fn covers(rule: &str, prefix: &str) -> bool {
    rule.strip_prefix(prefix)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

fn family(rule: &str) -> &str {
    rule.split('.').next().unwrap_or_default()
}

/// These send whole requests as someone else instead of changing one input, and pass only
/// when every request that should be refused was refused.
fn about_access(rule: &str) -> bool {
    ["auth", "authz"].contains(&family(rule))
}

/// `Finding::tool` of what Semgrep found.
const SEMGREP: &str = "semgrep";
/// Reported by a run that Semgrep had no part in, and only then.
pub const SEMGREP_CHECK: &str = "static.semgrep";

impl Finding {
    /// Whether a later run in which this finding is absent proves that it is gone.
    /// `before` are the suites of the run that found it; `after` and `checks` belong to the
    /// later run, which must have completed. When in doubt the answer is no.
    pub fn proven_gone(&self, before: &[Suite], after: &[Suite], checks: &[CheckResult]) -> bool {
        use CheckOutcome::{Failed, Inconclusive, Passed};
        let examined = |c: &CheckResult, what: &Option<String>| {
            what.as_ref().is_none_or(|w| c.covered.contains(w))
        };
        if self.source == FindingSource::Static {
            // Source analysis reads everything again whatever else it finds. A file it had
            // to leave out may be where the bad input comes from.
            let own = || checks.iter().filter(|c| c.suite == Suite::Static);
            return own().any(|c| self.file.is_some() && examined(c, &self.file))
                // What our own analysis found does not need Semgrep to be proven gone.
                && own()
                    .filter(|c| c.rule_id != SEMGREP_CHECK || self.tool.as_deref() == Some(SEMGREP))
                    .all(|c| matches!(c.outcome, Passed | Failed));
        }
        let mut vouching = checks
            .iter()
            .filter(|c| c.outcome == Passed && covers(&self.rule_id, &c.rule_id));
        if about_access(&self.rule_id) {
            return vouching.next().is_some();
        }
        let answered = checks
            .iter()
            .any(|c| c.outcome == Passed && c.rule_id == "baseline");
        // Checks that look for the same weakness in another way share the first part of
        // their id. The validation checks each look for a weakness of their own.
        let doubted = family(&self.rule_id) != "validation"
            && checks
                .iter()
                .any(|c| c.outcome == Inconclusive && family(&c.rule_id) == family(&self.rule_id));
        // Any request can make an app leak, so all of them must have been sent again.
        let resent = family(&self.rule_id) != "canary" || before.iter().all(|s| after.contains(s));
        answered && !doubted && resent && vouching.any(|c| examined(c, &self.param))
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
            tool: None,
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
                covered: vec![],
            })
            .collect()
    }

    use CheckOutcome::{Failed, Inconclusive, Passed, Skipped};
    const ALL: &[Suite] = &Suite::ALL;

    #[test]
    fn only_the_check_that_found_it_can_clear_it() {
        let f = finding(FindingSource::Dynamic, "sqli.error-based");
        let gone = |list: &[(&str, CheckOutcome)]| {
            let list = [&[("baseline", Passed)], list].concat();
            f.proven_gone(ALL, ALL, &checks(&list))
        };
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
        let alone = checks(&[("sqli.error-based", Passed)]);
        assert!(
            !f.proven_gone(ALL, ALL, &alone),
            "the app never answered normally"
        );
    }

    #[test]
    fn the_same_input_or_file_must_have_been_examined() {
        let mut f = finding(FindingSource::Dynamic, "sqli.error-based");
        f.param = Some("q".into());
        let mut list = checks(&[("baseline", Passed), ("sqli.error-based", Passed)]);
        list[1].covered = vec!["page".into()];
        assert!(!f.proven_gone(ALL, ALL, &list));
        list[1].covered.push("q".into());
        assert!(f.proven_gone(ALL, ALL, &list));

        let mut f = finding(FindingSource::Static, "static.sqli");
        let mut list = checks(&[("static", Passed)]);
        list[0].covered = vec!["a.js".into()];
        assert!(!f.proven_gone(ALL, ALL, &list), "nobody knows where it was");
        f.file = Some("b.js".into());
        assert!(!f.proven_gone(ALL, ALL, &list));
        f.file = Some("a.js".into());
        assert!(f.proven_gone(ALL, ALL, &list));
        list[0].outcome = Failed;
        assert!(
            f.proven_gone(ALL, ALL, &list),
            "it found another problem, not this one"
        );
        for outcome in [Skipped, Inconclusive] {
            let mut list = list.clone();
            list.extend(checks(&[(SEMGREP_CHECK, outcome)]));
            f.tool = None;
            assert!(f.proven_gone(ALL, ALL, &list), "our own analysis looked");
            f.tool = Some("semgrep".into());
            assert!(!f.proven_gone(ALL, ALL, &list), "Semgrep did not look");
        }
        assert!(f.proven_gone(ALL, ALL, &list), "Semgrep looked again");
        list.extend(checks(&[("static.coverage", Inconclusive)]));
        assert!(!f.proven_gone(ALL, ALL, &list));
    }

    #[test]
    fn access_checks_stand_alone() {
        let mut f = finding(FindingSource::Dynamic, "authz.idor");
        f.param = Some("id".into());
        let list = checks(&[("authz.idor", Passed), ("authz.role-bypass", Inconclusive)]);
        assert!(f.proven_gone(ALL, ALL, &list));
        assert!(!f.proven_gone(ALL, ALL, &list[1..]));
    }

    #[test]
    fn a_leak_needs_the_same_requests_again() {
        let f = finding(FindingSource::Dynamic, "canary.leak");
        let list = checks(&[("baseline", Passed), ("canary.leak", Passed)]);
        let before = &[Suite::Injection, Suite::Canary];
        assert!(f.proven_gone(before, ALL, &list));
        assert!(!f.proven_gone(before, &[Suite::Canary], &list));
        assert!(!f.proven_gone(before, ALL, &list[1..]));
    }
}
