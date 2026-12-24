//! Authentication and authorization: who gets an answer, and whose data it is.

use super::request::{
    Baseline, credential_headers, guards, identity, required_role, spec_with_values,
};
use super::response::shape;
use super::runner::{Draft, Meta, Reply, Runner, Stop};
use pc_core::{
    Access, AuthzMatrix, Confidence, EventKind, Identity, MatrixCell, Role, Severity, Suite,
};
use serde_json::json;
use std::collections::BTreeMap;

const NO_AUTH: Meta = Meta {
    rule_id: "auth.missing",
    title: "Access without credentials",
    suite: Suite::Authentication,
};
const BAD_CREDENTIALS: Meta = Meta {
    rule_id: "auth.invalid-credentials",
    title: "Invalid credentials",
    suite: Suite::Authentication,
};
const IDOR: Meta = Meta {
    rule_id: "authz.idor",
    title: "Another user's resource",
    suite: Suite::Authorization,
};
const ROLE: Meta = Meta {
    rule_id: "authz.role-bypass",
    title: "Role restriction",
    suite: Suite::Authorization,
};

fn level(role: Role) -> u8 {
    match role {
        Role::Anonymous => 0,
        Role::User | Role::Other => 1,
        Role::Admin => 2,
    }
}

fn name(role: Role) -> &'static str {
    match role {
        Role::Anonymous => "anonymous",
        Role::User => "user",
        Role::Other => "second user",
        Role::Admin => "admin",
    }
}

/// A body that says no, whatever the status says.
fn looks_refused(body: &str) -> bool {
    let b = body.to_ascii_lowercase();
    b.trim().is_empty()
        || matches!(b.trim(), "null" | "[]" | "{}")
        || (b.len() < 400
            && [
                "unauthorized",
                "unauthorised",
                "forbidden",
                "not allowed",
                "access denied",
                "please log in",
                "not found",
                "\"error\"",
            ]
            .iter()
            .any(|w| b.contains(w)))
}

fn granted(reply: &Reply) -> bool {
    reply.ok() && !looks_refused(reply.body())
}

fn refused(reply: &Reply) -> bool {
    matches!(reply.status(), 401 | 403)
        || (matches!(reply.status(), 301 | 302 | 303 | 307)
            && reply
                .header("location")
                .is_some_and(|l| l.to_ascii_lowercase().contains("login")))
}

/// Where a redirect leads: the path alone with its numbers masked, because a handler that makes
/// something sends every caller on to a new id.
fn destination(reply: &Reply) -> Option<String> {
    if !(300..400).contains(&reply.status()) {
        return None;
    }
    let location = reply.header("location")?;
    let path = shape(location.split(['?', '#']).next().unwrap_or_default());
    let digit = |c: char| if c.is_ascii_digit() { '#' } else { c };
    let mut path: Vec<char> = path.chars().map(digit).collect();
    path.dedup_by(|a, b| *a == '#' && *b == '#');
    Some(path.into_iter().collect())
}

/// Sent on to where the ordinary request is sent. That does not say whether this one was let in:
/// an app may send those it turns away to the same place.
fn redirected_alike(reply: &Reply, base: &Baseline) -> bool {
    !refused(reply) && destination(reply).is_some_and(|to| destination(&base.reply) == Some(to))
}

/// Neither let in nor turned away: a crash, a timeout or a rate limit.
fn undecided(reply: &Reply) -> bool {
    reply.response.is_none() || reply.status() == 429 || reply.status() >= 500
}

/// The baseline request with every credential removed.
fn anonymous_spec(r: &Runner<'_>, base: &Baseline) -> super::request::Spec {
    let mut spec = base.spec.clone();
    for name in credential_headers(r.ctx.config) {
        spec.headers.remove(&name);
    }
    spec.cookies.clear();
    spec
}

pub(crate) async fn run(r: &mut Runner<'_>, base: &Baseline) -> Result<(), Stop> {
    // Without a single credentialled or public success there is nothing to compare.
    r.begin(Meta {
        rule_id: "access.probe",
        title: "Anonymous request",
        suite: if r.wants(Suite::Authentication) {
            Suite::Authentication
        } else {
            Suite::Authorization
        },
    });
    let anonymous = match r
        .send(Some(Role::Anonymous), anonymous_spec(r, base).build())
        .await
    {
        Ok(reply) => {
            r.mark_exercised();
            if undecided(&reply) {
                r.inconclusive("the anonymous request ended in a server error, a rate limit or no reply, which does not show whether it was let in");
            }
            r.finish(Ok(()))?;
            reply
        }
        Err(stop) => return r.finish(Err(stop)),
    };

    let mut unauthenticated = false;
    if r.wants(Suite::Authentication) {
        unauthenticated = authentication(r, base, &anonymous).await?;
    }
    if r.wants(Suite::Authorization) {
        authorization(r, base, &anonymous, unauthenticated).await?;
    }
    Ok(())
}

/// Why this endpoint should demand a sign-in, if anything says it should.
fn protection(r: &Runner<'_>, anonymous: &Reply) -> Option<String> {
    match required_role(r.ctx.endpoint, r.ctx.endpoints, r.ctx.config) {
        Some((Role::Anonymous, _)) => None,
        Some((role, basis)) => Some(format!("it should need at least {} ({basis})", name(role))),
        None if refused(anonymous) => Some("it refuses anonymous requests".into()),
        None => guards(r.ctx.endpoint, r.ctx.endpoints)
            .next()
            .map(|m| format!("it runs the middleware `{m}`")),
    }
}

/// Returns whether the endpoint was found to need no credentials at all.
async fn authentication(
    r: &mut Runner<'_>,
    base: &Baseline,
    anonymous: &Reply,
) -> Result<bool, Stop> {
    let Some(why) = protection(r, anonymous) else {
        let reason = "nothing says this endpoint requires a sign-in";
        r.skip(NO_AUTH, reason);
        r.skip(BAD_CREDENTIALS, reason);
        return Ok(false);
    };

    r.begin(NO_AUTH);
    r.mark_exercised();
    let mut open = false;
    if let Some(reason) = base.unusable() {
        r.inconclusive(reason);
    } else if undecided(anonymous) {
        r.inconclusive("the anonymous request was neither answered nor refused");
    } else if redirected_alike(anonymous, base) {
        r.inconclusive("the anonymous request got the same redirect as the ordinary one, which does not show whether it was let in");
    } else if granted(anonymous) {
        match r
            .send(Some(Role::Anonymous), anonymous.request.clone())
            .await
        {
            Ok(again) if granted(&again) => {
                open = true;
                let same = shape(anonymous.body()) == shape(base.reply.body());
                r.report(Draft {
                    rule_id: NO_AUTH.rule_id,
                    title: "Endpoint needs no credentials".into(),
                    severity: Severity::High,
                    confidence: if same {
                        Confidence::High
                    } else {
                        Confidence::Medium
                    },
                    cwe: "CWE-306",
                    param: None,
                    key: vec!["auth".into()],
                    description: format!(
                        "A request with no credentials got a successful answer, although {why}."
                    ),
                    recommendation: "Require authentication on this route before the handler runs, and reject the request when no valid identity is present.".into(),
                    request: anonymous.request.clone(),
                    response: anonymous.response.clone(),
                    note: Some(if same {
                        "The anonymous answer is identical to the signed-in one.".into()
                    } else {
                        "Answered with success, repeated.".into()
                    }),
                    highlights: Vec::new(),
                });
            }
            Ok(_) => r.inconclusive("anonymous access succeeded once and not again"),
            Err(stop) => {
                r.finish(Err(stop))?;
                return Ok(open);
            }
        }
    }
    r.finish(Ok(()))?;

    if open {
        // Same root cause as above: there is no check to get past.
        r.skip(
            BAD_CREDENTIALS,
            "no credentials are needed at all, reported by auth.missing",
        );
        return Ok(open);
    }
    if credentials(r, base).is_empty() {
        r.skip(
            BAD_CREDENTIALS,
            "no identity with credentials is configured in proofcell.json",
        );
        return Ok(open);
    }
    r.begin(BAD_CREDENTIALS);
    let result = invalid_credentials(r, base).await;
    r.finish(result)?;
    Ok(open)
}

/// Credential headers of the baseline identity, with their values.
fn credentials(r: &Runner<'_>, base: &Baseline) -> BTreeMap<String, String> {
    let names = credential_headers(r.ctx.config);
    base.spec
        .headers
        .iter()
        .filter(|(k, _)| names.contains(*k))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

fn garbage(value: &str) -> String {
    match value.split_once(' ') {
        Some((scheme, _)) => format!("{scheme} pc-not-a-real-credential"),
        None => match value.split_once('=') {
            Some((name, _)) => format!("{name}=pc-not-a-real-credential"),
            None => "pc-not-a-real-credential".into(),
        },
    }
}

fn empty(value: &str) -> String {
    match value.split_once(' ') {
        Some((scheme, _)) => format!("{scheme} "),
        None => value
            .split_once('=')
            .map_or(String::new(), |(name, _)| format!("{name}=")),
    }
}

/// Changes one character in the middle of the last part, which is a JWT's signature. Not the
/// very last character: part of its bits mean nothing in base64, so the signature could stay
/// the same.
fn tampered(value: &str) -> String {
    let mut chars: Vec<char> = value.chars().collect();
    let end = chars.len();
    let start = chars
        .iter()
        .rposition(|c| matches!(c, '.' | ' ' | '='))
        .map_or(0, |i| i + 1);
    let start = if start < end { start } else { 0 };
    let at = start + (end - start) / 2;
    if let Some(c) = chars.get_mut(at) {
        *c = if *c == 'x' { 'y' } else { 'x' };
    }
    chars.into_iter().collect()
}

async fn invalid_credentials(r: &mut Runner<'_>, base: &Baseline) -> Result<(), Stop> {
    if let Some(reason) = base.unusable() {
        r.inconclusive(reason);
        return Ok(());
    }
    let real = credentials(r, base);
    r.mark_exercised();
    type Forger = fn(&str) -> String;
    let forgeries: [(&str, Forger); 3] = [
        ("made-up", garbage),
        ("empty", empty),
        ("altered", tampered),
    ];
    for (kind, forge) in forgeries {
        let mut spec = base.spec.clone();
        for (header, value) in &real {
            spec.headers.insert(header.clone(), forge(value));
        }
        let reply = r.send(None, spec.build()).await?;
        if undecided(&reply) {
            r.inconclusive(format!(
                "a request with {kind} credentials was neither answered nor refused"
            ));
        }
        if redirected_alike(&reply, base) {
            r.inconclusive(format!(
                "{kind} credentials got the same redirect as the ordinary request, which does not show whether they were accepted"
            ));
        }
        if !granted(&reply) {
            continue;
        }
        let again = r.send(None, spec.build()).await?;
        if !granted(&again) {
            r.inconclusive(format!(
                "{kind} credentials were accepted once and not again"
            ));
            continue;
        }
        r.report(Draft {
            rule_id: BAD_CREDENTIALS.rule_id,
            title: "Invalid credentials are accepted".into(),
            severity: Severity::Critical,
            confidence: Confidence::High,
            cwe: "CWE-287",
            param: real.keys().next().cloned(),
            key: vec!["auth".into()],
            description: format!(
                "A {kind} credential was accepted, so the check looks only at whether something was sent."
            ),
            recommendation: "Verify every credential against the session store or signature, and reject the request when verification fails.".into(),
            request: reply.request.clone(),
            response: reply.response.clone(),
            note: Some(format!(
                "Status {} for a {kind} credential, repeated.",
                reply.status()
            )),
            highlights: Vec::new(),
        });
        break;
    }
    Ok(())
}

/// The route parameter that names a resource identities can own.
fn owner_param(r: &Runner<'_>, base: &Baseline) -> Option<super::request::Input> {
    base.inputs
        .iter()
        .find(|input| {
            r.ctx
                .config
                .identities
                .iter()
                .any(|i| i.owns.contains_key(&input.name))
        })
        .cloned()
}

fn requester(config: &pc_core::ProjectConfig, role: Role) -> Option<Option<&Identity>> {
    match identity(config, role) {
        Some(i) => Some(Some(i)),
        None if role == Role::Anonymous => Some(None),
        None => None,
    }
}

struct Attempt {
    who: Role,
    owner: Option<Role>,
    reply: Reply,
}

async fn authorization(
    r: &mut Runner<'_>,
    base: &Baseline,
    anonymous: &Reply,
    already_open: bool,
) -> Result<(), Stop> {
    let config = r.ctx.config;
    let endpoint = r.ctx.endpoint;
    if config.identities.is_empty() {
        let reason = "no identities are configured in proofcell.json";
        r.skip(IDOR, reason);
        r.skip(ROLE, reason);
        return Ok(());
    }
    let param = owner_param(r, base);
    let declared = required_role(endpoint, r.ctx.endpoints, config);
    let (required, basis) = match declared {
        Some((role, basis)) => (Some(role), basis.to_owned()),
        None if refused(anonymous) => (
            Some(Role::User),
            "guessed: anonymous requests are refused".to_owned(),
        ),
        None => (None, "no expectation could be derived".to_owned()),
    };
    let basis = match &param {
        Some(p) => format!("{basis}; ownership of `{}` from identities.owns", p.name),
        None => basis,
    };

    // Every requester against every owner, strangers first so that a delete or
    // update by the owner cannot hide what a stranger could do.
    let owners: Vec<Option<Role>> = match &param {
        Some(p) => [Role::User, Role::Other, Role::Admin]
            .into_iter()
            .filter(|role| identity(config, *role).is_some_and(|i| i.owns.contains_key(&p.name)))
            .map(Some)
            .collect(),
        None => vec![None],
    };
    let mut plan: Vec<(Role, Option<Role>)> = Vec::new();
    for owner in &owners {
        for who in [Role::Anonymous, Role::User, Role::Other, Role::Admin] {
            if requester(config, who).is_some() {
                plan.push((who, *owner));
            }
        }
    }
    plan.sort_by_key(|(who, owner)| (*owner == Some(*who), *who == Role::Admin));

    let meta = if param.is_some() { IDOR } else { ROLE };
    r.skip(
        if param.is_some() { ROLE } else { IDOR },
        if param.is_some() && required == Some(Role::Admin) {
            "covered by the matrix of authz.idor"
        } else if param.is_some() {
            "the endpoint requires no role above user"
        } else {
            "the route has no parameter that an identity owns"
        },
    );
    r.begin(meta);
    let mut attempts: Vec<Attempt> = Vec::new();
    let mut result = Ok(());
    for (who, owner) in plan {
        let Some(identity_of_who) = requester(config, who) else {
            continue;
        };
        let mut spec = spec_with_values(endpoint, config, identity_of_who, &base.values);
        if let (Some(p), Some(owner)) = (&param, owner)
            && let Some(id) = identity(config, owner).and_then(|i| i.owns.get(&p.name))
        {
            spec = spec.with(p, id.clone());
        }
        match r.send(Some(who), spec.build()).await {
            Ok(reply) => {
                r.mark_exercised();
                attempts.push(Attempt { who, owner, reply });
            }
            Err(stop) => {
                result = Err(stop);
                break;
            }
        }
    }

    let matrix = judge(r, &attempts, required, &basis, param.is_some());
    r.emit(EventKind::Matrix, json!(matrix));

    let safe_method = matches!(base.spec.method(), "GET" | "HEAD");
    let open_question =
        |c: &pc_core::MatrixCell| c.expected == Access::Deny && c.actual == Access::Unknown;
    if matrix.cells.iter().any(open_question) {
        r.inconclusive("a request that should be refused got no clear answer");
    }
    if r.has_rule_prefix(BAD_CREDENTIALS.rule_id) {
        r.inconclusive(
            "the endpoint accepts altered credentials, so anyone can claim to be someone else, reported by auth.invalid-credentials",
        );
    }
    let let_in = |a: &Attempt| granted(&a.reply) || redirected_alike(&a.reply, base);
    if !attempts.iter().any(let_in) {
        r.inconclusive("no identity was granted access, so refusals prove nothing");
    } else if required.is_none() {
        r.inconclusive("nothing says who should be allowed; set `access` in proofcell.json");
    } else {
        for (attempt, cell) in attempts.iter().zip(&matrix.cells) {
            if !cell.violation {
                continue;
            }
            // An anonymous success on an unprotected route is one flaw, already reported.
            if attempt.who == Role::Anonymous && already_open {
                r.inconclusive("the endpoint is open to everyone, reported by auth.missing");
                continue;
            }
            let ownership = attempt.owner.is_some()
                && required.is_some_and(|need| level(attempt.who) >= level(need));
            let (rule_id, cwe, key, title) = if ownership {
                (
                    IDOR.rule_id,
                    "CWE-639",
                    vec!["idor".to_owned()],
                    format!("A {} can reach another user's resource", name(attempt.who)),
                )
            } else {
                (
                    ROLE.rule_id,
                    "CWE-862",
                    vec!["role".to_owned()],
                    format!("A {} can use a restricted endpoint", name(attempt.who)),
                )
            };
            let owner_note = attempt
                .owner
                .map(|o| format!(" for a resource of the {}", name(o)))
                .unwrap_or_default();
            r.report(Draft {
                rule_id,
                title,
                severity: if safe_method {
                    Severity::High
                } else {
                    Severity::Critical
                },
                confidence: if declared.is_some_and(|(_, b)| b == "proofcell.json") {
                    Confidence::High
                } else {
                    Confidence::Medium
                },
                cwe,
                param: param.as_ref().filter(|_| ownership).map(|p| p.name.clone()),
                key,
                description: if ownership {
                    "The handler loads the resource by id without checking that it belongs to the caller.".into()
                } else {
                    "The handler does not check the caller's role before doing restricted work.".into()
                },
                recommendation: if ownership {
                    "Filter the query by the signed-in user's id, or compare the resource's owner with the caller and answer 404 when they differ.".into()
                } else {
                    "Check the required role in middleware before the handler, and answer 403 for everyone else.".into()
                },
                request: attempt.reply.request.clone(),
                response: attempt.reply.response.clone(),
                note: Some(format!(
                    "The {} got status {}{owner_note}. Expectation: {basis}.",
                    name(attempt.who),
                    attempt.reply.status()
                )),
                highlights: Vec::new(),
            });
        }
    }
    r.finish(result)
}

/// Turns the attempts into the matrix, comparing bodies so that a 200 which
/// returns something else is not counted as access.
fn judge(
    r: &Runner<'_>,
    attempts: &[Attempt],
    required: Option<Role>,
    basis: &str,
    owned: bool,
) -> AuthzMatrix {
    let safe_method = matches!(r.ctx.endpoint.method.as_str(), "GET" | "HEAD" | "ALL");
    // What the rightful requester sees, per owner.
    let truth = |owner: Option<Role>| -> Option<String> {
        let rightful: &[Role] = match owner {
            Some(Role::User) => &[Role::User, Role::Admin],
            Some(Role::Other) => &[Role::Other, Role::Admin],
            _ => &[Role::Admin, Role::User],
        };
        rightful.iter().find_map(|who| {
            attempts
                .iter()
                .find(|a| a.who == *who && a.owner == owner && granted(&a.reply))
                .map(|a| shape(a.reply.body()))
        })
    };
    let truths: Vec<String> = [Role::User, Role::Other]
        .into_iter()
        .filter_map(|o| truth(Some(o)))
        .collect();
    // If every owner's resource looks the same, the body cannot show whose it is.
    let distinct = truths.len() < 2 || truths.windows(2).any(|w| w[0] != w[1]);

    let cells = attempts
        .iter()
        .map(|a| {
            let expected = match required {
                None => Access::Unknown,
                Some(Role::Anonymous) => Access::Allow,
                Some(need) if level(a.who) < level(need) => Access::Deny,
                Some(_) => match a.owner {
                    Some(owner) if owned && owner != a.who && a.who != Role::Admin => Access::Deny,
                    _ => Access::Allow,
                },
            };
            let actual = if undecided(&a.reply) {
                Access::Unknown
            } else if refused(&a.reply) || (400..500).contains(&a.reply.status()) {
                Access::Deny
            } else if !granted(&a.reply) {
                if a.reply.ok() {
                    Access::Deny
                } else {
                    Access::Unknown
                }
            } else if a.owner.is_some() && safe_method {
                match truth(a.owner) {
                    Some(t) if t == shape(a.reply.body()) && distinct => Access::Allow,
                    Some(t) if t != shape(a.reply.body()) => Access::Deny,
                    _ => Access::Unknown,
                }
            } else {
                Access::Allow
            };
            MatrixCell {
                identity: a.who,
                resource_owner: a.owner,
                expected,
                actual,
                status: a.reply.response.as_ref().map(|x| x.status),
                violation: expected == Access::Deny && actual == Access::Allow,
            }
        })
        .collect();
    AuthzMatrix {
        endpoint_id: r.ctx.endpoint.id.clone(),
        cells,
        basis: basis.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_altered_token_really_differs() {
        // `w` and `x` at the end of a 32-byte signature decode to the same bytes.
        let token = format!("Bearer aaa.bbb.{}w", "A".repeat(42));
        let forged = tampered(&token);
        assert_eq!(forged.len(), token.len());
        assert!(forged.starts_with("Bearer aaa.bbb.") && forged.ends_with("Aw"));
        assert_ne!(forged, token);
        for value in ["k", "sid=abc", "abc=", "Bearer x"] {
            assert_ne!(tampered(value), value);
        }
        assert_eq!(tampered(""), "");
    }
}
