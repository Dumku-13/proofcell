//! A CycloneDX 1.6 software bill of materials, in JSON.

use crate::Ecosystem;
use chrono::{DateTime, SecondsFormat, Utc};
use pc_core::Dependency;
use serde_json::{Map, Value, json};
use uuid::Uuid;

/// One installed package.
pub struct Component<'a> {
    pub dependency: &'a Dependency,
    /// Whether it is a version from the public registry. Only such a package gets a `purl`,
    /// so that no tool takes a private one for the public package of the same name.
    pub from_registry: bool,
}

/// What names the project itself in the dependency graph.
const ROOT: &str = "project";

/// Percent-encodes what a package URL does not take as it is.
fn encoded(text: &str) -> String {
    text.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b".-_~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

/// `pkg:npm/%40scope/name@1.0.0`, `pkg:pypi/name@1.0.0`
fn purl(ecosystem: Ecosystem, name: &str, version: &str) -> String {
    let name = ecosystem.canonical(name);
    let path: Vec<String> = name.split('/').map(encoded).collect();
    let kind = match ecosystem {
        Ecosystem::Npm => "npm",
        Ecosystem::PyPi => "pypi",
    };
    format!("pkg:{kind}/{}@{}", path.join("/"), encoded(version))
}

fn component(component: &Component<'_>, reference: &str) -> Value {
    let dependency = component.dependency;
    let (group, name) = match dependency.name.split_once('/') {
        Some((scope, name)) if scope.starts_with('@') => (Some(scope), name),
        _ => (None, dependency.name.as_str()),
    };
    let mut entry = Map::new();
    let mut put = |key: &str, value: Value| {
        entry.insert(key.to_owned(), value);
    };
    put("type", json!("library"));
    put("bom-ref", json!(reference));
    put("name", json!(name));
    if let Some(group) = group {
        put("group", json!(group));
    }
    if !dependency.version.is_empty() {
        put("version", json!(dependency.version));
    }
    // `excluded` is for what is there for tests and building, not at run time.
    put(
        "scope",
        json!(if dependency.dev {
            "excluded"
        } else {
            "required"
        }),
    );
    if let Some(license) = &dependency.license {
        // Given as a name: `id` must be on the SPDX list, and a lockfile may say anything.
        put("licenses", json!([{ "license": { "name": license } }]));
    }
    if component.from_registry {
        put("purl", json!(reference));
    }
    Value::Object(entry)
}

/// The bill of materials of the project called `project`.
pub fn sbom(
    project: &str,
    ecosystem: Ecosystem,
    components: &[Component<'_>],
    now: DateTime<Utc>,
) -> Value {
    let mut direct = Vec::new();
    let listed: Vec<Value> = components
        .iter()
        .enumerate()
        .map(|(at, c)| {
            let d = c.dependency;
            // Unique, as each registry version is listed once.
            let reference = if c.from_registry {
                purl(ecosystem, &d.name, &d.version)
            } else {
                format!("local:{}@{}#{at}", d.name, d.version)
            };
            if d.direct {
                direct.push(reference.clone());
            }
            component(c, &reference)
        })
        .collect();
    json!({
        "bomFormat": "CycloneDX",
        "specVersion": "1.6",
        "serialNumber": format!("urn:uuid:{}", Uuid::new_v4()),
        "version": 1,
        "metadata": {
            "timestamp": now.to_rfc3339_opts(SecondsFormat::Secs, true),
            "tools": { "components": [{
                "type": "application",
                "name": "proofcell",
                "version": env!("CARGO_PKG_VERSION"),
            }]},
            "component": { "type": "application", "bom-ref": ROOT, "name": project },
        },
        "components": listed,
        "dependencies": [{ "ref": ROOT, "dependsOn": direct }],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::path::Path;

    fn keys(value: &Value) -> BTreeSet<&str> {
        value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect()
    }

    /// The required fields and fixed values of the CycloneDX 1.6 schema, for what is
    /// written here. The schema refuses unknown keys, so those are checked too.
    fn assert_valid(bom: &Value) {
        assert_eq!(bom["bomFormat"], "CycloneDX");
        assert_eq!(bom["specVersion"], "1.6");
        assert!(bom["version"].as_u64().unwrap() >= 1);
        let serial = bom["serialNumber"].as_str().unwrap();
        let uuid = serial.strip_prefix("urn:uuid:").unwrap();
        assert_eq!(Uuid::parse_str(uuid).unwrap().to_string(), uuid);
        assert!(keys(bom).is_subset(&BTreeSet::from([
            "bomFormat",
            "specVersion",
            "serialNumber",
            "version",
            "metadata",
            "components",
            "dependencies",
        ])));
        let components = bom["components"].as_array().unwrap();
        let project = &bom["metadata"]["component"];
        let mut references = BTreeSet::new();
        for c in components.iter().chain([project]) {
            // `type` and `name` are required of a component.
            assert!(["library", "application"].contains(&c["type"].as_str().unwrap()));
            assert!(!c["name"].as_str().unwrap().is_empty(), "{c}");
            assert!(references.insert(c["bom-ref"].as_str().unwrap()), "{c}");
            if let Some(scope) = c.get("scope") {
                assert!(["required", "optional", "excluded"].contains(&scope.as_str().unwrap()));
            }
            for license in c
                .get("licenses")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                assert_eq!(keys(license), BTreeSet::from(["license"]));
                assert_eq!(keys(&license["license"]), BTreeSet::from(["name"]));
            }
            assert!(keys(c).is_subset(&BTreeSet::from([
                "type", "bom-ref", "name", "group", "version", "scope", "licenses", "purl",
            ])));
        }
        for tool in bom["metadata"]["tools"]["components"].as_array().unwrap() {
            assert!(tool["type"].is_string() && tool["name"].is_string());
        }
        // Every `ref` is required, and names something listed.
        for dependency in bom["dependencies"].as_array().unwrap() {
            assert!(references.contains(dependency["ref"].as_str().unwrap()));
            for on in dependency["dependsOn"].as_array().unwrap() {
                assert!(references.contains(on.as_str().unwrap()), "{on}");
            }
        }
    }

    #[test]
    fn the_bom_of_a_fixture_has_every_required_field() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/vuln-express");
        let inventory = pc_analyzer::npm::inventory(&root).unwrap();
        let components: Vec<Component> = inventory
            .packages
            .iter()
            .map(|p| Component {
                dependency: &p.dependency,
                from_registry: p.unknown_source.is_none(),
            })
            .collect();
        let bom = sbom("vuln-express", Ecosystem::Npm, &components, Utc::now());
        assert_valid(&bom);
        assert_eq!(
            bom["components"].as_array().unwrap().len(),
            inventory.packages.len()
        );
        let direct = bom["dependencies"][0]["dependsOn"].as_array().unwrap();
        assert!(
            direct
                .iter()
                .any(|r| r.as_str().unwrap().starts_with("pkg:npm/express@")),
            "{direct:?}"
        );
    }

    #[test]
    fn scoped_private_and_unversioned_packages_are_written_safely() {
        let dependency = |name: &str, version: &str, dev| Dependency {
            name: name.into(),
            version: version.into(),
            direct: true,
            dev,
            license: Some("MIT".into()),
        };
        let public = dependency("@types/node", "24.0.0+build.1", true);
        let private = dependency("@corp/ui", "1.0.0", false);
        let unversioned = dependency("forked", "", false);
        let components = [
            Component {
                dependency: &public,
                from_registry: true,
            },
            Component {
                dependency: &private,
                from_registry: false,
            },
            Component {
                dependency: &unversioned,
                from_registry: false,
            },
        ];
        let bom = sbom("demo", Ecosystem::Npm, &components, Utc::now());
        assert_valid(&bom);
        let listed = &bom["components"];
        assert_eq!(listed[0]["purl"], "pkg:npm/%40types/node@24.0.0%2Bbuild.1");
        assert_eq!(listed[0]["group"], "@types");
        assert_eq!(listed[0]["name"], "node");
        assert_eq!(listed[0]["scope"], "excluded");
        assert!(listed[1].get("purl").is_none());
        assert!(listed[2].get("version").is_none() && listed[2].get("purl").is_none());
        assert_eq!(
            bom["dependencies"][0]["dependsOn"]
                .as_array()
                .unwrap()
                .len(),
            3
        );

        let python = dependency("Flask_Login", "0.6.3", false);
        let component = Component {
            dependency: &python,
            from_registry: true,
        };
        let bom = sbom("demo", Ecosystem::PyPi, &[component], Utc::now());
        assert_valid(&bom);
        assert_eq!(bom["components"][0]["purl"], "pkg:pypi/flask-login@0.6.3");
        assert_eq!(bom["components"][0]["name"], "Flask_Login");
    }
}
