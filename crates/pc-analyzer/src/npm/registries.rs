//! Which registry a project takes each package from. A lockfile written with
//! `omit-lockfile-registry-resolved` leaves the address out, and npm then asks whatever
//! registry is configured.

use super::{ELSEWHERE, name_and_spec, read, registry_path, valid_name};
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::Path;

/// The registry lines of an `.npmrc`, as `(scope, address)`. The other lines, which may
/// hold tokens, are not looked at.
fn settings(text: &str) -> impl Iterator<Item = (Option<String>, String)> {
    let unquote = |s: &str| s.trim().trim_matches(['"', '\'']).to_owned();
    let lines = text.trim_start_matches('\u{feff}').lines();
    lines.filter_map(move |line| {
        let (key, value) = line.split_once('=')?;
        let (key, value) = (unquote(key), unquote(value));
        if key == "registry" {
            return Some((None, value));
        }
        let scope = key.strip_suffix(":registry")?;
        let named = scope
            .strip_prefix('@')
            .is_some_and(|s| valid_name(s) && !s.contains('/'));
        named.then(|| (Some(scope.to_owned()), value))
    })
}

/// An `.npmrc` cut down to which registry serves what, without tokens or passwords. An
/// import that keeps this in place of the file lets an install know which names are not
/// public ones.
pub fn registry_settings(npmrc: &str) -> String {
    settings(npmrc)
        .map(|(scope, address)| {
            let address = without_login(&address);
            match scope {
                Some(scope) => format!("{scope}:registry={address}\n"),
                None => format!("registry={address}\n"),
            }
        })
        .collect()
}

/// `https://user:password@host/path` without what is before the `@`.
fn without_login(address: &str) -> String {
    let (scheme, rest) = address.split_once("://").unwrap_or(("https", address));
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (host, path) = rest.split_at(end);
    let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
    let path = path.split(['?', '#']).next().unwrap_or_default();
    format!("{scheme}://{host}{path}")
}

#[derive(Debug, Default)]
pub(crate) struct Registries {
    /// Packages without a scope of their own come from another registry.
    default_elsewhere: bool,
    /// Scopes with a registry of their own, and whether it is another one.
    scopes: BTreeMap<String, bool>,
    /// There are settings that cannot be read: nothing can be assumed about any name.
    unknown: bool,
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
        let path = root.join(".npmrc");
        match path.symlink_metadata() {
            // Only a file that is not there says nothing.
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            _ => match read(&path, ".npmrc") {
                Ok(Some(bytes)) => found.npmrc(&String::from_utf8_lossy(&bytes)),
                _ => found.unknown = true,
            },
        }
        found
    }

    fn set(&mut self, scope: Option<&str>, elsewhere: bool) {
        match scope {
            Some(scope) => *self.scopes.entry(scope.to_owned()).or_default() |= elsewhere,
            None => self.default_elsewhere |= elsewhere,
        }
    }

    fn npmrc(&mut self, text: &str) {
        for (scope, value) in settings(text) {
            self.set(scope.as_deref(), !is_public(&value));
        }
    }

    pub fn elsewhere(&self, name: &str) -> bool {
        if self.unknown {
            return true;
        }
        let scope = name.split_once('/').map(|(scope, _)| scope);
        scope
            .and_then(|s| self.scopes.get(s))
            .copied()
            .unwrap_or(self.default_elsewhere)
    }

    /// Whether the public registry may hold somebody else's package of this name: its
    /// scope has a registry of its own, or the settings cannot be read to tell.
    pub fn unsafe_to_guess(&self, name: &str) -> bool {
        let scope = name.split_once('/').map(|(scope, _)| scope);
        self.unknown || scope.is_some_and(|s| self.scopes.get(s) == Some(&true))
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
