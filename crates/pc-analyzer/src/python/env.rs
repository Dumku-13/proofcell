//! Databases the app needs, and made-up values for what it reads from the environment.

use super::facts::{EnvKind, EnvRead};
use crate::secrets::is_secret_name;
use crate::select::{fake_value, from_system, url_variable};
use pc_core::{ServiceKind, ServiceSpec};
use std::collections::{BTreeMap, BTreeSet};

/// What the kept code says about the databases it uses.
pub(crate) struct Usage<'a> {
    /// Imported packages, by their name on pypi.org.
    pub imported: &'a BTreeSet<String>,
    /// Packages that will be installed, drivers loaded by name among them.
    pub installed: &'a BTreeSet<String>,
    pub strings: &'a BTreeSet<&'a str>,
    /// Whether an async engine of SQLAlchemy is made.
    pub asynchronous: bool,
}

impl Usage<'_> {
    fn imports(&self, names: &[&str]) -> bool {
        names.iter().any(|n| self.imported.contains(*n))
    }

    fn installs(&self, names: &[&str]) -> bool {
        names.iter().any(|n| self.installed.contains(*n))
    }

    fn says(&self, words: &[&str]) -> bool {
        self.strings
            .iter()
            .any(|s| words.iter().any(|w| s.starts_with(w)))
    }

    fn orm(&self) -> bool {
        self.imports(&["sqlalchemy", "sqlmodel"])
    }
}

const POSTGRES: [&str; 5] = [
    "psycopg2-binary",
    "psycopg2",
    "psycopg",
    "asyncpg",
    "psycopg-binary",
];
const MYSQL: [&str; 4] = [
    "pymysql",
    "aiomysql",
    "mysqlclient",
    "mysql-connector-python",
];
const MONGO: [&str; 4] = ["motor", "pymongo", "beanie", "mongoengine"];
const REDIS: [&str; 2] = ["redis", "aioredis"];

pub(crate) fn services(usage: &Usage<'_>, env: &BTreeSet<&str>) -> Vec<ServiceSpec> {
    let sqlite = usage.says(&["sqlite"]);
    // A driver that only a list names is for production; a URL in the code that points at
    // SQLite says what the app runs with here.
    let by_name = |drivers: &[&str]| usage.orm() && !sqlite && usage.installs(drivers);
    let mut kinds = Vec::new();
    if usage.imports(&POSTGRES)
        || usage.says(&["postgresql", "postgres://", "postgres+"])
        || by_name(&POSTGRES)
    {
        kinds.push(ServiceKind::Postgres);
    }
    if usage.imports(&MYSQL) || usage.says(&["mysql:", "mysql+", "mariadb"]) || by_name(&MYSQL) {
        kinds.push(ServiceKind::Mysql);
    }
    if usage.imports(&MONGO) || usage.says(&["mongodb"]) {
        kinds.push(ServiceKind::Mongo);
    }
    if usage.imports(&REDIS) || usage.says(&["redis://"]) {
        kinds.push(ServiceKind::Redis);
    }
    kinds
        .into_iter()
        .map(|kind| ServiceSpec {
            kind,
            env: url_variable(kind, env),
            seed: None,
        })
        .collect()
}

/// The connection URL in the form that the libraries the app uses take.
pub(crate) fn service_url(kind: ServiceKind, usage: &Usage<'_>) -> String {
    let has = |name: &str| usage.installed.contains(name);
    let plain = crate::select::service_url(kind);
    // The code itself turns `postgresql://` into the form its driver takes.
    let converts = usage.says(&["postgresql+", "mysql+"]) && usage.says(&["postgresql://"]);
    let scheme = match kind {
        ServiceKind::Postgres if usage.imported.contains("tortoise-orm") => "postgres",
        ServiceKind::Postgres if !usage.orm() || converts => "postgresql",
        ServiceKind::Postgres if usage.asynchronous && has("asyncpg") => "postgresql+asyncpg",
        ServiceKind::Postgres if has("psycopg2") || has("psycopg2-binary") => "postgresql",
        ServiceKind::Postgres if has("psycopg") => "postgresql+psycopg",
        ServiceKind::Postgres => "postgresql",
        ServiceKind::Mysql if !usage.orm() || converts => "mysql",
        ServiceKind::Mysql if usage.asynchronous && has("aiomysql") => "mysql+aiomysql",
        ServiceKind::Mysql if has("pymysql") => "mysql+pymysql",
        ServiceKind::Mysql if has("mysql-connector-python") => "mysql+mysqlconnector",
        _ => return plain.to_owned(),
    };
    plain.split_once("://").map_or_else(
        || plain.to_owned(),
        |(_, rest)| format!("{scheme}://{rest}"),
    )
}

fn database_word(name: &str) -> bool {
    let upper = name.to_uppercase();
    [
        "POSTGRES", "PG", "DB_", "DATABASE", "MYSQL", "MARIADB", "MONGO", "REDIS",
    ]
    .iter()
    .any(|w| upper.contains(w))
        || upper.ends_with("DB")
}

/// A value for `name`, or `None` to leave it to the code's own default.
fn value(
    name: &str,
    read: &EnvRead,
    port: u16,
    services: &[ServiceSpec],
    usage: &Usage<'_>,
) -> Option<String> {
    let upper = name.to_uppercase();
    let url = ["URL", "URI", "DSN"].iter().any(|w| upper.contains(w));
    if database_word(name) && !services.is_empty() {
        return Some(fake_value(name, port, services));
    }
    let secret = is_secret_name(name);
    if let Some(default) = &read.default {
        // A secret written in the code is not the sandbox's secret.
        return Some(if secret {
            fake_value(name, port, services)
        } else {
            default.clone()
        });
    }
    if !read.required && !secret {
        // Unset, or whatever the code makes of it.
        return None;
    }
    Some(match read.kind {
        EnvKind::Number if upper.ends_with("PORT") => port.to_string(),
        EnvKind::Number => "10".to_owned(),
        EnvKind::Flag => "false".to_owned(),
        EnvKind::Email => "user@example.com".to_owned(),
        EnvKind::List => "[]".to_owned(),
        _ if url && database_word(name) => {
            let driver = if usage.installed.contains("aiosqlite") && usage.asynchronous {
                "sqlite+aiosqlite"
            } else {
                "sqlite"
            };
            format!("{driver}:///./proofcell.db")
        }
        EnvKind::Url => "http://external.invalid".to_owned(),
        EnvKind::Text if upper.contains("EMAIL") => "user@example.com".to_owned(),
        EnvKind::Text => fake_value(name, port, services),
    })
}

pub(crate) fn environment(
    reads: &BTreeMap<String, EnvRead>,
    port: u16,
    services: &[ServiceSpec],
    usage: &Usage<'_>,
) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    for (name, read) in reads {
        if from_system(name) || name.starts_with("PYTHON") {
            continue;
        }
        if let Some(value) = value(name, read, port, services, usage) {
            env.insert(name.clone(), value);
        }
    }
    env.insert("PORT".to_owned(), port.to_string());
    for service in services {
        if !service.env.is_empty() {
            env.insert(service.env.clone(), service_url(service.kind, usage));
        }
    }
    env
}
