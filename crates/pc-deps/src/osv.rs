//! A client for <https://api.osv.dev>. The service is not trusted: answers are size
//! limited, ids are checked before they go into an address, links are built here rather
//! than taken from an answer, and anything that would leave a package looking checked when
//! it was not is an error.

use anyhow::{Context, Result, bail, ensure};
use futures_util::{StreamExt, TryStreamExt, stream};
use pc_core::{Advisory, Severity};
use reqwest::{Client, StatusCode, Url};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

pub const OSV_API: &str = "https://api.osv.dev";
/// Says what is asking and nothing about who or where.
const USER_AGENT: &str = "proofcell-dependency-check";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
const TOTAL_TIMEOUT: Duration = Duration::from_secs(120);
const BATCH: usize = 500;
/// How many times a list of results may be continued.
const MAX_PAGES: usize = 20;
const MAX_ADVISORIES: usize = 3000;
const PARALLEL: usize = 8;
const MAX_BATCH_BYTES: usize = 8 * 1024 * 1024;
const MAX_ADVISORY_BYTES: usize = 2 * 1024 * 1024;
const MAX_LIST: usize = 20;
const MAX_SUMMARY: usize = 500;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct PackageVersion {
    pub name: String,
    pub version: String,
}

#[derive(Debug, Clone)]
pub struct Osv {
    base: String,
}

impl Default for Osv {
    fn default() -> Self {
        Self {
            base: OSV_API.to_owned(),
        }
    }
}

#[derive(Serialize)]
struct Query<'a> {
    package: Value,
    version: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    page_token: Option<String>,
}

#[derive(Deserialize)]
struct BatchAnswer {
    results: Vec<QueryAnswer>,
}

#[derive(Deserialize)]
struct QueryAnswer {
    #[serde(default)]
    vulns: Vec<Found>,
    next_page_token: Option<String>,
}

#[derive(Deserialize)]
struct Found {
    id: String,
}

/// An id that is safe in an address and as a key.
fn valid_id(id: &str) -> bool {
    id.len() <= 100
        && id.starts_with(|c: char| c.is_ascii_alphanumeric())
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || ":_.-".contains(c))
}

/// One line of plain text from text of any kind.
fn plain(text: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    line.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(MAX_SUMMARY)
        .collect()
}

fn rating(severity: Option<&Value>) -> Option<Severity> {
    match severity?.as_str()?.to_ascii_uppercase().as_str() {
        "CRITICAL" => Some(Severity::Critical),
        "HIGH" => Some(Severity::High),
        "MODERATE" | "MEDIUM" => Some(Severity::Medium),
        "LOW" => Some(Severity::Low),
        _ => None,
    }
}

/// What one advisory says about one installed package; `None` if it was withdrawn.
fn advisory(id: &str, detail: &Value, package: &PackageVersion) -> Option<Advisory> {
    if detail.get("withdrawn").is_some_and(|w| !w.is_null()) {
        return None;
    }
    let text = |key: &str| detail.get(key).and_then(Value::as_str).map(plain);
    let summary = text("summary")
        .filter(|s| !s.is_empty())
        .or_else(|| text("details").filter(|s| !s.is_empty()))
        .unwrap_or_else(|| "No summary is published".to_owned());
    let list = |value: Option<&Value>| value.and_then(Value::as_array).cloned().unwrap_or_default();
    let aliases = list(detail.get("aliases"))
        .iter()
        .filter_map(Value::as_str)
        .filter(|a| valid_id(a))
        .take(MAX_LIST)
        .map(str::to_owned)
        .collect();
    let fixed: BTreeSet<String> = list(detail.get("affected"))
        .iter()
        .filter(|a| {
            a.pointer("/package/ecosystem").and_then(Value::as_str) == Some("npm")
                && a.pointer("/package/name").and_then(Value::as_str) == Some(&package.name)
        })
        .flat_map(|a| list(a.get("ranges")))
        // A `GIT` range holds commits, not versions.
        .filter(|r| r.get("type").and_then(Value::as_str) != Some("GIT"))
        .flat_map(|r| list(r.get("events")))
        .filter_map(|e| e.get("fixed").and_then(Value::as_str).map(str::to_owned))
        .filter(|v| {
            v.len() <= 100
                && v.chars()
                    .all(|c| c.is_ascii_alphanumeric() || ".-+".contains(c))
        })
        .collect();
    Some(Advisory {
        id: id.to_owned(),
        aliases,
        package: package.name.clone(),
        version: package.version.clone(),
        summary,
        severity: rating(detail.pointer("/database_specific/severity")),
        fixed_in: fixed.into_iter().take(MAX_LIST).collect(),
        url: format!("https://osv.dev/vulnerability/{id}"),
    })
}

/// The body of an answer, if it is no larger than `limit`.
async fn body(mut response: reqwest::Response, limit: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.context("read the answer")? {
        ensure!(
            bytes.len() + chunk.len() <= limit,
            "the answer is over the limit of {limit} bytes"
        );
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

impl Osv {
    /// Another address for the same interface, for tests. Plain `http` only on this machine.
    pub fn at(base: &str) -> Result<Self> {
        let url = Url::parse(base).context("the address of the vulnerability service")?;
        let local = matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"));
        ensure!(
            url.scheme() == "https" || (url.scheme() == "http" && local),
            "the vulnerability service must be asked over https"
        );
        Ok(Self {
            base: base.trim_end_matches('/').to_owned(),
        })
    }

    /// The published vulnerabilities of `packages`, most severe first. All or nothing: an
    /// error means that none of them count as checked.
    pub async fn lookup(&self, packages: &[PackageVersion]) -> Result<Vec<Advisory>> {
        tokio::time::timeout(TOTAL_TIMEOUT, self.ask(packages))
            .await
            .context("the vulnerability service took too long")?
    }

    async fn ask(&self, packages: &[PackageVersion]) -> Result<Vec<Advisory>> {
        let client = Client::builder()
            .user_agent(USER_AGENT)
            .timeout(REQUEST_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .build()
            .context("set up the connection")?;
        let found = self.matches(&client, packages).await?;
        // Owned values only: borrowed ones would keep this future off other threads.
        let ids: Vec<String> = found.keys().cloned().collect();
        let details: BTreeMap<String, Value> = stream::iter(ids)
            .map(|id| detail(client.clone(), format!("{}/v1/vulns/{id}", self.base), id))
            .buffer_unordered(PARALLEL)
            .try_collect()
            .await?;
        let mut advisories: Vec<Advisory> = found
            .iter()
            .flat_map(|(id, affected)| {
                let detail = &details[id];
                affected
                    .iter()
                    .filter_map(|package| advisory(id, detail, package))
            })
            .collect();
        advisories.sort_by(|a, b| {
            let rank = |x: &Advisory| x.severity.map(|s| s as i8).unwrap_or(-1);
            rank(b)
                .cmp(&rank(a))
                .then_with(|| (&a.package, &a.version, &a.id).cmp(&(&b.package, &b.version, &b.id)))
        });
        Ok(advisories)
    }

    /// Which advisories touch which of the packages.
    async fn matches<'a>(
        &self,
        client: &Client,
        packages: &'a [PackageVersion],
    ) -> Result<BTreeMap<String, BTreeSet<&'a PackageVersion>>> {
        let mut found: BTreeMap<String, BTreeSet<&PackageVersion>> = BTreeMap::new();
        let mut waiting: Vec<(&PackageVersion, Option<String>)> =
            packages.iter().map(|p| (p, None)).collect();
        for _page in 0..MAX_PAGES {
            let mut continued = Vec::new();
            for batch in waiting.chunks(BATCH) {
                let queries: Vec<Query> = batch
                    .iter()
                    .map(|(p, token)| Query {
                        package: json!({ "name": p.name, "ecosystem": "npm" }),
                        version: &p.version,
                        page_token: token.clone(),
                    })
                    .collect();
                let response = client
                    .post(format!("{}/v1/querybatch", self.base))
                    .json(&json!({ "queries": queries }))
                    .send()
                    .await
                    .context("ask the vulnerability service")?;
                ensure!(
                    response.status() == StatusCode::OK,
                    "the vulnerability service answered {}",
                    response.status()
                );
                let answer: BatchAnswer =
                    serde_json::from_slice(&body(response, MAX_BATCH_BYTES).await?)
                        .context("the answer of the vulnerability service")?;
                // Matched by position, so a short list would leave packages unanswered.
                ensure!(
                    answer.results.len() == batch.len(),
                    "the vulnerability service answered {} of {} queries",
                    answer.results.len(),
                    batch.len()
                );
                for ((package, _), result) in batch.iter().zip(answer.results) {
                    for vuln in result.vulns {
                        ensure!(valid_id(&vuln.id), "the answer holds an unusable id");
                        found.entry(vuln.id).or_default().insert(package);
                    }
                    ensure!(
                        found.len() <= MAX_ADVISORIES,
                        "more than {MAX_ADVISORIES} advisories"
                    );
                    if let Some(token) = result.next_page_token.filter(|t| !t.is_empty()) {
                        continued.push((*package, Some(token)));
                    }
                }
            }
            if continued.is_empty() {
                return Ok(found);
            }
            waiting = continued;
        }
        bail!("the list of vulnerabilities does not end")
    }
}

/// One advisory in full, with the id it was asked for.
async fn detail(client: Client, url: String, id: String) -> Result<(String, Value)> {
    let response = client
        .get(url)
        .send()
        .await
        .context("ask the vulnerability service")?;
    // Listed but gone: still reported, with what little is known.
    if response.status() == StatusCode::NOT_FOUND {
        return Ok((id, Value::Null));
    }
    ensure!(
        response.status() == StatusCode::OK,
        "the vulnerability service answered {}",
        response.status()
    );
    let detail = serde_json::from_slice(&body(response, MAX_ADVISORY_BYTES).await?)
        .context("an advisory of the vulnerability service")?;
    Ok((id, detail))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::{Path, State};
    use axum::http::{HeaderMap, header};
    use axum::response::{IntoResponse, Redirect, Response};
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use std::sync::{Arc, Mutex};

    /// What the fake service was asked: the User-Agent and body of each request.
    type Asked = Arc<Mutex<Vec<(String, Value)>>>;

    async fn serve(router: Router) -> Osv {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, router).await });
        Osv::at(&format!("http://{address}")).unwrap()
    }

    fn packages(list: &[(&str, &str)]) -> Vec<PackageVersion> {
        list.iter()
            .map(|(name, version)| PackageVersion {
                name: (*name).to_owned(),
                version: (*version).to_owned(),
            })
            .collect()
    }

    async fn batch(
        State(asked): State<Asked>,
        headers: HeaderMap,
        Json(request): Json<Value>,
    ) -> Json<Value> {
        let agent = headers[header::USER_AGENT].to_str().unwrap().to_owned();
        asked.lock().unwrap().push((agent, request.clone()));
        let results: Vec<Value> = request["queries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|q| match q["package"]["name"].as_str().unwrap() {
                // Its list comes in two pages.
                "express" if q.get("page_token").is_none() => json!({
                    "vulns": [{ "id": "GHSA-aaaa", "modified": "x" }],
                    "next_page_token": "more"
                }),
                "express" => json!({ "vulns": [{ "id": "GHSA-cccc" }] }),
                "ms" => json!({ "vulns": [{ "id": "GHSA-bbbb" }, { "id": "GHSA-gone" }] }),
                _ => json!({}),
            })
            .collect();
        Json(json!({ "results": results }))
    }

    async fn detail(Path(id): Path<String>) -> Response {
        let body = match id.as_str() {
            "GHSA-aaaa" => json!({
                "id": id,
                "summary": "Open redirect\u{7} in express",
                "aliases": ["CVE-2024-1", "<script>"],
                "database_specific": { "severity": "MODERATE" },
                "affected": [
                    { "package": { "ecosystem": "npm", "name": "express" }, "ranges": [
                        { "type": "SEMVER", "events": [{ "introduced": "0" }, { "fixed": "4.19.2" }] },
                        { "type": "GIT", "events": [{ "fixed": "abc123" }] }
                    ]},
                    { "package": { "ecosystem": "npm", "name": "other" }, "ranges": [
                        { "type": "SEMVER", "events": [{ "fixed": "9.9.9" }] }
                    ]}
                ],
                "references": [{ "type": "WEB", "url": "https://evil.invalid/" }]
            }),
            "GHSA-bbbb" => json!({
                "details": "\nSlow regular expression.\nMore text.",
                "database_specific": { "severity": "CRITICAL" }
            }),
            "GHSA-cccc" => json!({ "summary": "Taken back", "withdrawn": "2025-01-01T00:00:00Z" }),
            _ => return StatusCode::NOT_FOUND.into_response(),
        };
        Json(body).into_response()
    }

    #[tokio::test]
    async fn advisories_are_read_and_only_names_and_versions_are_sent() {
        let asked = Asked::default();
        let router = Router::new()
            .route("/v1/querybatch", post(batch))
            .route("/v1/vulns/{id}", get(detail))
            .with_state(asked.clone());
        let osv = serve(router).await;
        let wanted = packages(&[("express", "4.18.0"), ("ms", "0.7.0"), ("debug", "4.3.4")]);
        let found = osv.lookup(&wanted).await.unwrap();

        let ids: Vec<&str> = found.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, ["GHSA-bbbb", "GHSA-aaaa", "GHSA-gone"]);
        let express = &found[1];
        assert_eq!(express.severity, Some(Severity::Medium));
        assert_eq!(express.summary, "Open redirect  in express");
        assert_eq!(express.aliases, ["CVE-2024-1"]);
        assert_eq!(express.fixed_in, ["4.19.2"]);
        assert_eq!(express.url, "https://osv.dev/vulnerability/GHSA-aaaa");
        assert_eq!(found[0].summary, "Slow regular expression.");
        assert_eq!(found[2].severity, None);

        let asked = asked.lock().unwrap();
        assert_eq!(asked[0].0, USER_AGENT);
        assert_eq!(
            asked[0].1,
            json!({ "queries": [
                { "package": { "name": "express", "ecosystem": "npm" }, "version": "4.18.0" },
                { "package": { "name": "ms", "ecosystem": "npm" }, "version": "0.7.0" },
                { "package": { "name": "debug", "ecosystem": "npm" }, "version": "4.3.4" },
            ]})
        );
        // Only the query with more to give is asked again.
        assert_eq!(asked.len(), 2);
        assert_eq!(asked[1].1["queries"].as_array().unwrap().len(), 1);
    }

    async fn failure(router: Router) -> String {
        let osv = serve(router).await;
        let error = osv.lookup(&packages(&[("ms", "1.0.0")])).await.unwrap_err();
        format!("{error:#}")
    }

    #[tokio::test]
    async fn an_answer_that_cannot_be_trusted_fails_the_whole_check() {
        let answering = |body: Value| {
            Router::new().route("/v1/querybatch", post(move || async move { Json(body) }))
        };
        let short = failure(answering(json!({ "results": [] }))).await;
        assert!(short.contains("answered 0 of 1"), "{short}");
        let hostile = json!({ "results": [{ "vulns": [{ "id": "../../x?y=1" }] }] });
        let hostile = failure(answering(hostile)).await;
        assert!(hostile.contains("unusable id"), "{hostile}");
        let endless = json!({ "results": [{ "next_page_token": "again" }] });
        let endless = failure(answering(endless)).await;
        assert!(endless.contains("does not end"), "{endless}");
        let huge = "x".repeat(MAX_BATCH_BYTES + 1);
        let huge = Router::new().route("/v1/querybatch", post(move || async move { huge }));
        let huge = failure(huge).await;
        assert!(huge.contains("over the limit"), "{huge}");
        let down = Router::new().route(
            "/v1/querybatch",
            post(|| async { StatusCode::SERVICE_UNAVAILABLE }),
        );
        let down = failure(down).await;
        assert!(down.contains("503"), "{down}");
    }

    #[tokio::test]
    async fn a_redirect_is_not_followed() {
        let followed = Arc::new(Mutex::new(false));
        let seen = followed.clone();
        let router = Router::new()
            .route(
                "/v1/querybatch",
                post(|| async { Redirect::temporary("/elsewhere") }),
            )
            .route(
                "/elsewhere",
                post(move || async move {
                    *seen.lock().unwrap() = true;
                    Json(json!({ "results": [{}] }))
                }),
            );
        let error = failure(router).await;
        assert!(error.contains("307"), "{error}");
        assert!(!*followed.lock().unwrap());
    }

    #[test]
    fn only_https_or_this_machine_may_be_asked() {
        for bad in [
            "http://api.osv.dev",
            "http://10.0.0.1",
            "ftp://x",
            "nonsense",
        ] {
            assert!(Osv::at(bad).is_err(), "{bad}");
        }
        assert!(Osv::at("https://api.osv.dev").is_ok());
        assert_eq!(Osv::default().base, OSV_API);
    }
}
