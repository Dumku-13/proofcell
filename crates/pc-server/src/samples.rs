//! One example request per endpoint, set without editing `proofcell.json` by hand. It is kept
//! in the settings text of the project, where the rest stays exactly as the user wrote it.

use crate::api::{
    ApiResult, bad, change_settings, check_size, find_project, in_use, missing, settings_text,
};
use crate::state::Shared;
use anyhow::Context;
use axum::extract::{Path as UrlPath, Query, State};
use axum::routing::get;
use axum::{Json, Router};
use pc_core::{Project, ProjectConfig, Sample};
use serde::Deserialize;
use serde_json::value::RawValue;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;
use uuid::Uuid;

const FIELD: &str = "samples";

pub fn routes() -> Router<Shared> {
    Router::new()
        .route(
            "/projects/{id}/samples",
            get(sample).put(save_sample).delete(drop_sample),
        )
        .route("/samples", get(sample_apps))
}

/// Where the apps to try Proofcell on are, next to `ui/dist`.
const APPS: &str = "fixtures";

/// The apps with planted flaws that come with Proofcell, to import with one click.
async fn sample_apps() -> ApiResult<Json<Value>> {
    let found = tokio::task::spawn_blocking(|| apps_in(Path::new(APPS)));
    Ok(Json(json!({ "samples": found.await.map_err(bad)? })))
}

fn apps_in(folder: &Path) -> Vec<Value> {
    ["vuln-express", "vuln-fastapi"]
        .into_iter()
        .filter_map(|name| {
            let path = std::path::absolute(folder.join(name)).ok()?;
            let stack = pc_analyzer::stack(&path)?;
            Some(json!({ "name": name, "stack": stack, "path": path }))
        })
        .collect()
}

#[derive(Deserialize)]
struct Of {
    endpoint: String,
}

async fn sample(
    State(s): State<Shared>,
    UrlPath(id): UrlPath<Uuid>,
    Query(Of { endpoint }): Query<Of>,
) -> ApiResult<Json<Value>> {
    let _hold = s.use_project(id).ok_or_else(in_use)?;
    let project = find_project(&s, id).await?;
    let sample = match settings_text(&project).await? {
        Some(text) => sample_in(&text, &endpoint).map_err(bad)?,
        None => None,
    };
    Ok(Json(json!({ "sample": sample })))
}

async fn save_sample(
    State(s): State<Shared>,
    UrlPath(id): UrlPath<Uuid>,
    Query(Of { endpoint }): Query<Of>,
    Json(sample): Json<Sample>,
) -> ApiResult<Json<Project>> {
    change(s, id, endpoint, Some(sample)).await
}

async fn drop_sample(
    State(s): State<Shared>,
    UrlPath(id): UrlPath<Uuid>,
    Query(Of { endpoint }): Query<Of>,
) -> ApiResult<Json<Project>> {
    change(s, id, endpoint, None).await
}

async fn change(
    s: Shared,
    id: Uuid,
    endpoint: String,
    sample: Option<Sample>,
) -> ApiResult<Json<Project>> {
    // A task of its own: a client that hangs up must not end this halfway.
    tokio::spawn(async move {
        // Held from reading the text to replacing it, so no other change gets lost.
        let _change = s.change_project(id).ok_or_else(in_use)?;
        let project = find_project(&s, id).await?;
        // One can still be removed after its endpoint is gone.
        if sample.is_some() {
            let known = s.endpoints(&project).await?;
            if !known.iter().any(|e| e.id == endpoint) {
                return Err(missing("Endpoint"));
            }
        }
        let text = settings_text(&project).await?.unwrap_or_default();
        let text = with_sample(&text, &endpoint, sample.as_ref())
            .map_err(bad)?
            .ok_or_else(|| missing("Sample"))?;
        check_size(&text)?;
        // Which endpoint, never the values: a request can hold a password or a token.
        let action = match sample {
            Some(_) => "sample.save",
            None => "sample.remove",
        };
        s.guard
            .record(action, &format!("{endpoint} of {}", project.name))
            .map_err(anyhow::Error::from)?;
        Ok(Json(change_settings(&s, project, text).await?))
    })
    .await
    .map_err(bad)?
}

/// Read as runs read it: of a key that is there twice, the last one counts.
fn sample_in(text: &str, endpoint: &str) -> serde_json::Result<Option<Sample>> {
    let value: Value = serde_json::from_str(without_bom(text))?;
    let mut config: ProjectConfig = serde_json::from_value(value)?;
    Ok(config.samples.remove(endpoint))
}

fn without_bom(text: &str) -> &str {
    text.trim_start_matches('\u{feff}')
}

/// The settings with the sample of one endpoint set or removed. `None` if there is none to
/// remove. Only the list of samples is written anew.
fn with_sample(
    text: &str,
    endpoint: &str,
    sample: Option<&Sample>,
) -> anyhow::Result<Option<String>> {
    let text = match without_bom(text) {
        t if t.trim().is_empty() => "{\n}\n",
        t => t,
    };
    let fields: BTreeMap<String, &RawValue> =
        serde_json::from_str(text).context("proofcell.json")?;
    let old = fields.get(FIELD).map(|v| v.get());
    let mut samples: BTreeMap<String, &RawValue> = match old {
        Some(list) => serde_json::from_str(list).context("`samples` in proofcell.json")?,
        None => BTreeMap::new(),
    };
    let new = sample.map(written).transpose()?;
    match &new {
        Some(value) => {
            samples.insert(endpoint.to_owned(), value);
        }
        None if samples.remove(endpoint).is_none() => return Ok(None),
        None => {}
    }
    let lines: Vec<String> = samples
        .iter()
        .map(|(id, value)| format!("\n    {}: {}", json!(id), value.get()))
        .collect();
    let list = match lines.is_empty() {
        true => "{}".to_owned(),
        false => format!("{{{}\n  }}", lines.join(",")),
    };
    Ok(Some(match old {
        Some(old) => {
            // `old` is a part of `text`, so this is where it starts.
            let start = old.as_ptr() as usize - text.as_ptr() as usize;
            format!("{}{list}{}", &text[..start], &text[start + old.len()..])
        }
        None => {
            let end = text.rfind('}').context("expected a JSON object")?;
            let comma = if fields.is_empty() { "" } else { "," };
            let (before, after) = (text[..end].trim_end(), &text[end..]);
            format!("{before}{comma}\n  \"{FIELD}\": {list}\n{after}")
        }
    }))
}

/// As JSON, indented to stand in the list. A line break is never inside a JSON string.
fn written(sample: &Sample) -> anyhow::Result<Box<RawValue>> {
    let text = serde_json::to_string_pretty(sample)?.replace('\n', "\n    ");
    Ok(RawValue::from_string(text)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(id: &str) -> Sample {
        Sample {
            params: BTreeMap::from([("id".into(), id.into())]),
            body: Some(json!({ "note": "line\nbreak \"quoted\" }" })),
            ..Default::default()
        }
    }

    fn set(text: &str, id: &str) -> String {
        let new = with_sample(text, "GET /a/:id", Some(&sample(id)));
        let new = new.unwrap().unwrap();
        let config: ProjectConfig = serde_json::from_str(&new).unwrap();
        let read = &config.samples["GET /a/:id"];
        assert_eq!(read.params["id"], id, "{new}");
        assert_eq!(read.body, sample(id).body, "{new}");
        new
    }

    #[test]
    fn the_apps_that_are_there_can_be_imported() {
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
        let apps = apps_in(&fixtures);
        assert_eq!(apps[0]["name"], "vuln-express");
        assert_eq!(apps[0]["stack"], "express");
        for app in &apps {
            assert!(Path::new(app["path"].as_str().unwrap()).is_absolute());
        }
        assert!(apps_in(&fixtures.join("no-such-folder")).is_empty());
    }

    #[test]
    fn everything_else_stays_as_the_user_wrote_it() {
        let before = "{ \"port\": 81,\n\n  \"env\": {\"Z\":\"1\", \"A\":\"}\"},\n  \"samples\" : ";
        let other = r#"{ "query" : {"z":"1","a":"2"},  "body": {"z":1.0,"a":[]} }"#;
        let after = ",\n\t\"entry\": \"a.js\" }\r\n";
        let text = format!("{before}{{\"POST /b\": {other}}}{after}");
        let new = set(&text, "7");
        assert!(new.starts_with(before) && new.ends_with(after), "{new}");
        assert!(new.contains(other), "{new}");
        // Again and again the same, not a little further to the right each time.
        assert_eq!(set(&new, "7"), new);
        let removed = with_sample(&new, "GET /a/:id", None).unwrap().unwrap();
        assert!(removed.starts_with(before) && removed.ends_with(after));
        assert!(removed.contains(other) && !removed.contains("GET /a/:id"));
    }

    #[test]
    fn the_list_is_added_where_there_is_none() {
        for text in ["", " \n", "{}", "\u{feff}{ }\n"] {
            set(text, "1");
        }
        let new = set("{\n  \"port\": 81\n}\n", "1");
        assert!(new.starts_with("{\n  \"port\": 81,\n  \"samples\": {\n    \"GET /a/:id\": {"));
        assert!(new.ends_with("}\n  }\n}\n"), "{new}");
    }

    #[test]
    fn of_a_list_that_is_there_twice_the_last_one_counts() {
        let list = |id: &str| format!(r#""samples":{{"GET /a/:id":{{"params":{{"id":"{id}"}}}}}}"#);
        let text = format!("\u{feff}{{{},{}}}", list("1"), list("2"));
        let id = |text: &str| {
            let sample = sample_in(text, "GET /a/:id").unwrap().unwrap();
            sample.params["id"].clone()
        };
        assert_eq!(id(&text), "2");
        let new = with_sample(&text, "GET /a/:id", Some(&sample("3")));
        assert_eq!(id(&new.unwrap().unwrap()), "3");
    }

    #[test]
    fn nothing_to_remove_and_broken_settings_are_told_apart() {
        assert!(with_sample("{}", "GET /a", None).unwrap().is_none());
        for broken in ["[", "[]", r#"{"samples":[]}"#] {
            assert!(with_sample(broken, "GET /a", Some(&Sample::default())).is_err());
        }
    }
}
