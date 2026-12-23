//! Which registry a project takes each package from. A lockfile written with
//! `omit-lockfile-registry-resolved` leaves the address out, and npm then asks whatever
//! registry is configured.

use super::{ELSEWHERE, name_and_spec, read, registry_path};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Debug, Default)]
pub(crate) struct Registries {
    /// Packages without a scope of their own come from another registry.
    default_elsewhere: bool,
    /// Scopes with a registry of their own, and whether it is another one.
    scopes: BTreeMap<String, bool>,
}

fn is_public(address: &str) -> bool {
    registry_path(&format!("{}/", address.trim_end_matches('/'))) == Some("")
}

impl Registries {
    /// From `.npmrc` and `publishConfig` of the project at `root`. A file that is there
    /// but cannot be read makes every package one from elsewhere.
    pub fn read(root: &Path, manifest: &Value) -> Self {
        let mut found = Self::default();
        let publish = manifest.get("publishConfig").and_then(Value::as_object);
        // The project's own scope, if it publishes elsewhere: its packages are private.
        let own_scope = manifest
            .get("name")
            .and_then(Value::as_str)
            .and_then(|n| n.split_once('/'))
            .map(|(scope, _)| scope);
        for (key, value) in publish.into_iter().flatten() {
            let elsewhere = !value.as_str().is_some_and(is_public);
            match key.strip_suffix(":registry") {
                Some(scope) => found.set(Some(scope), elsewhere),
                None if key == "registry" && elsewhere => found.set(own_scope, true),
                None => {}
            }
        }
        match read(&root.join(".npmrc"), ".npmrc") {
            Ok(Some(bytes)) => found.npmrc(&String::from_utf8_lossy(&bytes)),
            Ok(None) => {}
            Err(_) => found.default_elsewhere = true,
        }
        found
    }

    fn set(&mut self, scope: Option<&str>, elsewhere: bool) {
        match scope {
            Some(scope) => *self.scopes.entry(scope.to_owned()).or_default() |= elsewhere,
            None => self.default_elsewhere |= elsewhere,
        }
    }

    /// Only the registry lines are looked at: the rest holds tokens.
    fn npmrc(&mut self, text: &str) {
        let unquote = |s: &str| s.trim().trim_matches(['"', '\'']).to_owned();
        for line in text.trim_start_matches('\u{feff}').lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let (key, value) = (unquote(key), unquote(value));
            if key == "registry" {
                self.set(None, !is_public(&value));
            } else if let Some(scope) = key.strip_suffix(":registry")
                && scope.starts_with('@')
            {
                self.set(Some(scope), !is_public(&value));
            }
        }
    }

    pub fn elsewhere(&self, name: &str) -> bool {
        let scope = name.split_once('/').map(|(scope, _)| scope);
        scope
            .and_then(|s| self.scopes.get(s))
            .copied()
            .unwrap_or(self.default_elsewhere)
    }

    /// Why an entry filed under `key` cannot be taken from the public registry.
    pub fn problem(&self, entry: &Value, key: &str) -> Option<&'static str> {
        if entry.get("resolved").is_some() || entry.get("inBundle") == Some(&true.into()) {
            return None;
        }
        // An alias says which package it really is.
        let version = entry.get("version").and_then(Value::as_str).unwrap_or("");
        let name = match version.strip_prefix("npm:") {
            Some(alias) => name_and_spec(alias).0,
            None => entry.get("name").and_then(Value::as_str).unwrap_or(key),
        };
        self.elsewhere(name).then_some(ELSEWHERE)
    }
}
