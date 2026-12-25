//! Sends requests, counts them, reports them and keeps the books: one result
//! per check, one finding per root cause.

use super::DynamicContext;
use pc_core::{
    Callback, Canary, CanaryKind, CheckOutcome, CheckResult, Confidence, EventKind, Evidence,
    Finding, FindingSource, HttpRequest, HttpResponse, Role, Severity, Suite, TargetError,
};
use serde_json::json;
use std::collections::BTreeSet;
use std::time::Duration;
use uuid::Uuid;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_PER_CHECK: u32 = 80;
const MAX_TOTAL: u32 = 700;
const EVIDENCE_BODY: usize = 16 * 1024;

/// Every check note is written lower-case, mid-sentence style, at its call
/// site; this is the one place that capitalizes it for display.
fn capitalize_first(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

#[derive(Debug)]
pub(crate) enum Stop {
    /// The guard said no. Nothing else may be sent.
    Refused(String),
    /// A request cap was reached.
    Budget,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Meta {
    pub rule_id: &'static str,
    pub title: &'static str,
    pub suite: Suite,
}

/// One request and everything it caused.
#[derive(Debug, Clone)]
pub(crate) struct Reply {
    pub request: HttpRequest,
    pub response: Option<HttpResponse>,
    pub callbacks: Vec<Callback>,
    pub logs: Vec<String>,
}

impl Reply {
    pub fn status(&self) -> u16 {
        self.response.as_ref().map_or(0, |r| r.status)
    }

    pub fn body(&self) -> &str {
        self.response.as_ref().map_or("", |r| r.body.as_str())
    }

    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status())
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.response
            .as_ref()?
            .headers
            .get(name)
            .map(String::as_str)
    }

    pub fn called_back(&self, token: &str) -> bool {
        self.callbacks
            .iter()
            .any(|c| c.path.contains(token) || c.body.contains(token))
    }
}

pub(crate) struct Draft {
    pub rule_id: &'static str,
    pub title: String,
    pub severity: Severity,
    pub confidence: Confidence,
    pub cwe: &'static str,
    pub param: Option<String>,
    /// What identifies the root cause. The endpoint is added to it.
    pub key: Vec<String>,
    pub description: String,
    pub recommendation: String,
    pub request: HttpRequest,
    pub response: Option<HttpResponse>,
    pub note: Option<String>,
    /// Exact substrings of the response that prove it, for the UI and reports
    /// to mark. Empty when the proof is not one short piece of the body (a
    /// status-code comparison, a matrix cell).
    pub highlights: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Channel {
    Response,
    Logs,
    Callback,
}

#[derive(Debug, Clone)]
pub(crate) struct Leak {
    pub channel: Channel,
    pub canary: Canary,
    pub request: HttpRequest,
    pub response: Option<HttpResponse>,
}

struct Current {
    meta: Meta,
    requests: u32,
    /// Requests that were answered, and not with a refusal: 401, 403 or 429.
    exercised: u32,
    found: bool,
    inconclusive: Option<String>,
    note: Option<String>,
    /// What the check left out, which matters where it found nothing.
    left_out: Option<String>,
    /// Keys of the inputs that got a payload, and of those where one went unanswered.
    probed: BTreeSet<String>,
    unanswered: BTreeSet<String>,
}

pub(crate) struct Runner<'a> {
    pub ctx: DynamicContext<'a>,
    pub canaries: Vec<Canary>,
    pub leaks: Vec<Leak>,
    pub scanned: u32,
    total: u32,
    current: Option<Current>,
    /// Name and key of every input of the endpoint, set once they are known.
    pub inputs: Vec<(String, String)>,
    findings: Vec<Finding>,
    /// (Canary value, channel) a more specific check already explained (path
    /// traversal reading the planted file out of the *response*, say). The
    /// canary suite only reports a leak no other finding already accounts
    /// for on that same channel, so the same root cause is not reported
    /// twice under two different rule ids -- while a leak of that same
    /// value through a channel the other check never looked at (the
    /// application log, a callback) is still new information and still gets
    /// reported.
    accounted_canaries: std::collections::HashSet<(String, Channel)>,
    /// Whether any request in the whole session got past authentication and
    /// rate limiting to a real answer. A check with nothing to observe
    /// because every request was turned away must not read as exercised.
    answered_any: bool,
    /// On a sign-in endpoint whose ordinary request works, a refusal is the app's verdict on
    /// the input we changed. Anywhere else it may only mean that a session has ended.
    pub refusal_is_answer: bool,
    /// The status of the ordinary request, if it did not succeed. Then an answer like it only
    /// shows that the app turned the request away, not that the code behind that is safe.
    pub never_accepted: Option<u16>,
}

impl<'a> Runner<'a> {
    pub fn new(ctx: DynamicContext<'a>) -> Self {
        let canaries = ctx
            .target
            .canaries()
            .into_iter()
            // Short values could appear by chance and would prove nothing.
            .filter(|c| c.value.len() >= 8)
            .collect();
        Self {
            ctx,
            canaries,
            leaks: Vec::new(),
            scanned: 0,
            total: 0,
            current: None,
            inputs: Vec::new(),
            findings: Vec::new(),
            accounted_canaries: std::collections::HashSet::new(),
            answered_any: false,
            refusal_is_answer: false,
            never_accepted: None,
        }
    }

    /// Call when a check's own finding already explains a canary showing up
    /// on a specific channel (path traversal reading the planted file out of
    /// the response, say), so the canary suite does not also report it as an
    /// unexplained leak there -- a leak of that value through a different
    /// channel is still new information.
    pub fn account_for_canary(&mut self, value: &str, channel: Channel) {
        self.accounted_canaries.insert((value.to_owned(), channel));
    }

    pub fn canary_is_accounted_for(&self, value: &str, channel: Channel) -> bool {
        self.accounted_canaries
            .contains(&(value.to_owned(), channel))
    }

    pub fn answered_any(&self) -> bool {
        self.answered_any
    }

    pub fn wants(&self, suite: Suite) -> bool {
        self.ctx.suites.contains(&suite)
    }

    pub fn file_canaries(&self) -> Vec<Canary> {
        self.canaries
            .iter()
            .filter(|c| c.kind == CanaryKind::File)
            .cloned()
            .collect()
    }

    pub fn begin(&mut self, meta: Meta) {
        self.current = Some(Current {
            meta,
            requests: 0,
            exercised: 0,
            found: false,
            inconclusive: None,
            note: None,
            left_out: None,
            probed: BTreeSet::new(),
            unanswered: BTreeSet::new(),
        });
    }

    /// The check cannot prove anything either way. A finding still wins over this.
    pub fn inconclusive(&mut self, reason: impl Into<String>) {
        if let Some(c) = &mut self.current {
            c.inconclusive.get_or_insert_with(|| reason.into());
        }
    }

    pub fn left_out(&mut self, note: String) {
        if let Some(c) = &mut self.current {
            c.left_out = Some(note);
        }
    }

    pub fn note(&mut self, note: impl Into<String>) {
        if let Some(c) = &mut self.current {
            let note = note.into();
            match &mut c.note {
                Some(existing) if !existing.contains(&note) => {
                    existing.push_str("; ");
                    existing.push_str(&note);
                }
                Some(_) => {}
                None => c.note = Some(note),
            }
        }
    }

    /// Records that a payload in this input was sent and what became of it. An input counts
    /// as examined only if the app dealt with every payload.
    pub fn probed(&mut self, input: String, reply: &Reply) {
        let headers = &reply.request.headers;
        if headers.values().any(|v| v.contains(char::is_control)) {
            // HTTP cannot carry this value, so an attacker could not send it either.
            return;
        }
        let silent = reply.response.is_none() || reply.status() == 429;
        if silent {
            // Python servers drop the connection where the app puts such a value into a
            // header of its answer, which Node answers with a server error.
            let refused_header = reply.logs.iter().any(|line| {
                line.contains("Illegal header value") || line.contains("Invalid HTTP header value")
            });
            let why = if refused_header {
                ": its server cannot write the value into a header of the answer, and closed the connection"
            } else {
                ""
            };
            self.inconclusive(format!(
                "a payload in {input} got no answer from the app{why}"
            ));
        }
        if let Some(c) = &mut self.current {
            // The same answers `send` does not count as reaching the handler.
            if silent || matches!(reply.status(), 401 | 403) {
                c.unanswered.insert(input.clone());
            }
            c.probed.insert(input);
        }
    }

    /// Names whose every input was examined; the same name may exist in the query and body.
    fn covered(&self, check: &Current) -> Vec<String> {
        let examined = |key| check.probed.contains(key) && !check.unanswered.contains(key);
        let names: BTreeSet<&String> = self.inputs.iter().map(|(name, _)| name).collect();
        names
            .into_iter()
            .filter(|name| {
                let mut same = self.inputs.iter().filter(|(n, _)| n == *name);
                same.all(|(_, key)| examined(key))
            })
            .cloned()
            .collect()
    }

    /// For a check whose proof does not come from a normal answer.
    pub fn mark_exercised(&mut self) {
        if let Some(c) = &mut self.current {
            c.exercised += 1;
        }
    }

    /// Closes the current check and reports it. Passes a refusal on.
    pub fn finish(&mut self, result: Result<(), Stop>) -> Result<(), Stop> {
        let refused = match result {
            Ok(()) => None,
            Err(Stop::Budget) => {
                self.inconclusive("the request cap was reached before the check finished");
                None
            }
            Err(Stop::Refused(reason)) => {
                self.inconclusive(format!("stopped: {reason}"));
                Some(reason)
            }
        };
        if let Some(c) = self.current.take() {
            let examined = self.covered(&c);
            let (outcome, reason) = if c.found {
                (CheckOutcome::Failed, None)
            } else if let Some(reason) = c.inconclusive {
                (CheckOutcome::Inconclusive, Some(reason))
            } else if c.exercised == 0 {
                (
                    CheckOutcome::Inconclusive,
                    Some(match self.never_accepted {
                        Some(status) => format!(
                            "no test request got further than the ordinary one (status {status}), so nothing was proven"
                        ),
                        None => "every test request was refused or went unanswered, so nothing was proven".into(),
                    }),
                )
            } else {
                (CheckOutcome::Passed, None)
            };
            let left_out = c.left_out.filter(|_| outcome == CheckOutcome::Passed);
            let notes: Vec<String> = [reason, c.note, left_out].into_iter().flatten().collect();
            let note = (!notes.is_empty()).then(|| notes.join("; "));
            let covered = if outcome == CheckOutcome::Passed {
                examined
            } else {
                Vec::new()
            };
            self.emit_check(c.meta, outcome, c.requests, note, covered);
        }
        match refused {
            Some(reason) => Err(Stop::Refused(reason)),
            None => Ok(()),
        }
    }

    pub fn skip(&mut self, meta: Meta, reason: impl Into<String>) {
        self.emit_check(
            meta,
            CheckOutcome::Skipped,
            0,
            Some(reason.into()),
            Vec::new(),
        );
    }

    pub fn emit_check(
        &self,
        meta: Meta,
        outcome: CheckOutcome,
        requests: u32,
        note: Option<String>,
        covered: Vec<String>,
    ) {
        let check = CheckResult {
            rule_id: meta.rule_id.into(),
            title: meta.title.into(),
            suite: meta.suite,
            outcome,
            requests,
            note: note.map(|n| capitalize_first(&n)),
            covered,
        };
        self.emit(EventKind::Check, json!(check));
    }

    pub fn emit(&self, kind: EventKind, data: serde_json::Value) {
        self.ctx.sink.emit(kind, data);
    }

    /// Run-wide failure: the guard refused. Recorded so nothing reads as tested.
    pub fn abort(&mut self, reason: &str) {
        self.emit(
            EventKind::Error,
            json!({ "message": format!("testing stopped: {reason}") }),
        );
    }

    pub async fn send(
        &mut self,
        identity: Option<Role>,
        request: HttpRequest,
    ) -> Result<Reply, Stop> {
        let (rule_id, suite, used) = match &self.current {
            Some(c) => (c.meta.rule_id, c.meta.suite, c.requests),
            None => ("baseline", self.first_suite(), 0),
        };
        if self.total >= MAX_TOTAL || used >= MAX_PER_CHECK {
            return Err(Stop::Budget);
        }
        self.total += 1;
        let n = self.total;
        if let Some(c) = &mut self.current {
            c.requests += 1;
        }
        self.emit(
            EventKind::Request,
            json!({ "n": n, "suite": suite, "rule_id": rule_id, "identity": identity, "request": request }),
        );
        let result = tokio::time::timeout(REQUEST_TIMEOUT, self.ctx.target.send(&request)).await;
        let response = match result {
            Ok(Ok(response)) => {
                self.emit(EventKind::Response, json!({ "n": n, "response": response }));
                Some(response)
            }
            Ok(Err(TargetError::Refused(e))) => {
                self.emit(
                    EventKind::Response,
                    json!({ "n": n, "error": e.to_string() }),
                );
                return Err(Stop::Refused(e.to_string()));
            }
            Ok(Err(e)) => {
                self.emit(
                    EventKind::Response,
                    json!({ "n": n, "error": e.to_string() }),
                );
                None
            }
            Err(_) => {
                self.emit(
                    EventKind::Response,
                    json!({ "n": n, "error": "request timed out" }),
                );
                None
            }
        };
        if let Some(r) = &response
            && (!matches!(r.status, 401 | 403 | 429) || (self.refusal_is_answer && r.status != 429))
        {
            self.answered_any = true;
            let accepted = (200..400).contains(&r.status);
            if let Some(c) = &mut self.current
                && (accepted || self.never_accepted.is_none())
            {
                c.exercised += 1;
            }
        }
        // Both wait a moment for late arrivals; one wait covers both.
        let (logs, callbacks) = tokio::join!(
            self.ctx.target.drain_logs(),
            self.ctx.target.drain_callbacks()
        );
        let reply = Reply {
            request,
            response,
            callbacks,
            logs,
        };
        self.watch(&reply);
        Ok(reply)
    }

    /// Callbacks can arrive just after the response: waits briefly for one
    /// carrying `token`.
    pub async fn await_callback(&mut self, reply: &mut Reply, token: &str, wait: Duration) -> bool {
        let deadline = tokio::time::Instant::now() + wait;
        loop {
            if reply.called_back(token) {
                return true;
            }
            if tokio::time::Instant::now() >= deadline {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
            let more = self.ctx.target.drain_callbacks().await;
            if !more.is_empty() {
                reply.callbacks.extend(more.clone());
                let late = Reply {
                    callbacks: more,
                    logs: Vec::new(),
                    response: None,
                    ..reply.clone()
                };
                self.watch(&late);
            }
        }
    }

    fn first_suite(&self) -> Suite {
        self.ctx.suites.first().copied().unwrap_or(Suite::Injection)
    }

    /// Looks for planted secrets in everything a request produced.
    fn watch(&mut self, reply: &Reply) {
        self.scanned += 1;
        let response_text = reply.response.as_ref().map(|r| {
            let headers: Vec<&str> = r.headers.values().map(String::as_str).collect();
            format!("{}\n{}", headers.join("\n"), r.body)
        });
        let logs = reply.logs.join("\n");
        let callbacks: String = reply
            .callbacks
            .iter()
            .map(|c| {
                let headers: Vec<&str> = c.headers.values().map(String::as_str).collect();
                format!("{}\n{}\n{}\n", c.path, headers.join("\n"), c.body)
            })
            .collect();
        for canary in self.canaries.clone() {
            let encoded = super::request::encode(&canary.value);
            for (channel, text) in [
                (Channel::Response, response_text.as_deref().unwrap_or("")),
                (Channel::Logs, logs.as_str()),
                (Channel::Callback, callbacks.as_str()),
            ] {
                let seen = text.contains(&canary.value) || text.contains(&encoded);
                let known = self
                    .leaks
                    .iter()
                    .any(|l| l.channel == channel && l.canary == canary);
                if seen && !known {
                    self.leaks.push(Leak {
                        channel,
                        canary: canary.clone(),
                        request: reply.request.clone(),
                        response: reply.response.clone(),
                    });
                }
            }
        }
    }

    /// Records a finding. A second detector hitting the same root cause adds to
    /// the first one's evidence.
    pub fn report(&mut self, draft: Draft) {
        if let Some(c) = &mut self.current {
            c.found = true;
        }
        let endpoint = self.ctx.endpoint;
        let mut parts: Vec<&str> = vec![endpoint.id.as_str()];
        parts.extend(draft.key.iter().map(String::as_str));
        let fingerprint = Finding::fingerprint_of(&parts);
        if let Some(existing) = self
            .findings
            .iter_mut()
            .find(|f| f.fingerprint == fingerprint)
        {
            let also = format!("Also confirmed by {}.", draft.rule_id);
            let merged = existing.rule_id == draft.rule_id;
            if !merged {
                let note = existing.evidence.note.get_or_insert_with(String::new);
                if !note.contains(&also) {
                    if !note.is_empty() {
                        note.push(' ');
                    }
                    note.push_str(&also);
                }
                let rule = existing.rule_id.clone();
                self.note(format!("same flaw as {rule}, reported once"));
            }
            return;
        }
        let mut response = draft.response;
        if let Some(r) = &mut response
            && r.body.len() > EVIDENCE_BODY
        {
            let mut end = EVIDENCE_BODY;
            while !r.body.is_char_boundary(end) {
                end -= 1;
            }
            r.body.truncate(end);
            r.truncated = true;
        }
        // The code to fix is in the handler, not where its route is registered.
        let (file, line) = match (&endpoint.handler_file, endpoint.handler_line) {
            (Some(file), Some(line)) => (file, line),
            _ => (&endpoint.file, endpoint.line),
        };
        let finding = Finding {
            id: Uuid::new_v4(),
            project_id: self.ctx.project_id,
            session_id: Some(self.ctx.session_id),
            source: FindingSource::Dynamic,
            tool: None,
            rule_id: draft.rule_id.into(),
            title: draft.title,
            severity: draft.severity,
            confidence: draft.confidence,
            cwe: draft.cwe.into(),
            file: Some(file.clone()),
            line: Some(line),
            endpoint_id: Some(endpoint.id.clone()),
            param: draft.param,
            fingerprint,
            description: draft.description,
            evidence: Evidence {
                highlights: draft.highlights,
                request: Some(draft.request),
                response,
                trace: Vec::new(),
                note: draft.note,
            },
            recommendation: draft.recommendation,
        };
        self.emit(EventKind::Finding, json!(finding));
        self.findings.push(finding);
    }

    pub fn has_rule_prefix(&self, prefix: &str) -> bool {
        self.findings.iter().any(|f| f.rule_id.starts_with(prefix))
    }

    pub fn into_findings(mut self) -> Vec<Finding> {
        self.findings.sort_by_key(|f| std::cmp::Reverse(f.severity));
        self.findings
    }
}
