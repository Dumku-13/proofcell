//! Disposable databases next to the app, on the same internal network, with fake
//! credentials and data held in memory.

use crate::docker::{self, ContainerSpec, Owner};
use anyhow::{Context, Result, ensure};
use bollard::Docker;
use pc_core::{ServiceKind, ServiceSpec};
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

const MIB: i64 = 1024 * 1024;
const USER: &str = "proofcell";
const PASSWORD: &str = "proofcell-fake";
const DATABASE: &str = "app";
const MAX_SEED_BYTES: u64 = 20 * 1024 * 1024;
const SEED_DIR: &str = "/docker-entrypoint-initdb.d";
/// Holds the official entrypoint back until the seed file is in place. The name is
/// hidden, so the entrypoint does not take it for a seed.
const SEED_READY: &str = "/docker-entrypoint-initdb.d/.ready";
/// Stops the database after `$0` seconds. No `timeout` can: the official entrypoints switch
/// to the database's own user, which nothing without the right to kill may then signal, and
/// BusyBox's cannot stop a container it is the first process of. So the first process ends
/// itself, on which the kernel kills everything else in the container.
const LIMITED: &str = r#"trap 'exit 124' USR1
( sleep "$0"; kill -USR1 1 ) &
"$@" &
wait $!"#;
const WAIT_FOR_SEED: &str =
    "until [ -e /docker-entrypoint-initdb.d/.ready ]; do sleep 0.1; done; exec \"$@\"";

pub(crate) struct Service {
    /// Also the host name inside the sandbox.
    pub role: &'static str,
    pub image: &'static str,
    pub port: u16,
    pub url: &'static str,
    memory: i64,
    entrypoint: &'static str,
    cmd: &'static [&'static str],
    env: &'static [(&'static str, &'static str)],
    data_dirs: &'static [&'static str],
    /// Where it keeps sockets and scratch files. Everything else is read-only.
    run_dirs: &'static [&'static str],
    seed_name: Option<&'static str>,
    pub startup: Duration,
}

pub(crate) fn definition(kind: ServiceKind) -> Service {
    // The analyzer hands out these URLs too.
    match kind {
        ServiceKind::Postgres => Service {
            role: "postgres",
            image: "postgres:16-alpine",
            port: 5432,
            url: "postgres://proofcell:proofcell-fake@postgres:5432/app",
            memory: 512 * MIB,
            entrypoint: "docker-entrypoint.sh",
            cmd: &["postgres"],
            env: &[
                ("POSTGRES_USER", USER),
                ("POSTGRES_PASSWORD", PASSWORD),
                ("POSTGRES_DB", DATABASE),
            ],
            data_dirs: &["/var/lib/postgresql/data"],
            run_dirs: &["/var/run/postgresql", "/tmp"],
            seed_name: Some("seed.sql"),
            startup: Duration::from_secs(60),
        },
        ServiceKind::Mysql => Service {
            role: "mysql",
            image: "mysql:8.4",
            port: 3306,
            url: "mysql://proofcell:proofcell-fake@mysql:3306/app",
            // Its in-memory data directory counts against this.
            memory: 1536 * MIB,
            entrypoint: "docker-entrypoint.sh",
            // MySQL 8.4 users default to `caching_sha2_password`, which clients
            // refuse to use without TLS. The old `mysql` package cannot use it at all.
            cmd: &[
                "mysqld",
                "--mysql-native-password=ON",
                "--authentication-policy=mysql_native_password",
            ],
            env: &[
                ("MYSQL_USER", USER),
                ("MYSQL_PASSWORD", PASSWORD),
                ("MYSQL_ROOT_PASSWORD", PASSWORD),
                ("MYSQL_DATABASE", DATABASE),
            ],
            data_dirs: &["/var/lib/mysql"],
            run_dirs: &["/var/run/mysqld", "/var/lib/mysql-files", "/tmp"],
            seed_name: Some("seed.sql"),
            startup: Duration::from_secs(180),
        },
        ServiceKind::Mongo => Service {
            role: "mongo",
            image: "mongo:8.0",
            port: 27017,
            url: "mongodb://proofcell:proofcell-fake@mongo:27017/app?authSource=admin",
            memory: 1024 * MIB,
            entrypoint: "docker-entrypoint.sh",
            cmd: &["mongod", "--wiredTigerCacheSizeGB", "0.25"],
            env: &[
                ("MONGO_INITDB_ROOT_USERNAME", USER),
                ("MONGO_INITDB_ROOT_PASSWORD", PASSWORD),
                ("MONGO_INITDB_DATABASE", DATABASE),
            ],
            data_dirs: &["/data/db", "/data/configdb"],
            run_dirs: &["/tmp"],
            seed_name: Some("seed.js"),
            startup: Duration::from_secs(90),
        },
        ServiceKind::Redis => Service {
            role: "redis",
            image: "redis:7-alpine",
            port: 6379,
            url: "redis://redis:6379",
            memory: 256 * MIB,
            entrypoint: "docker-entrypoint.sh",
            cmd: &["redis-server", "--save", "", "--appendonly", "no"],
            env: &[],
            data_dirs: &["/data"],
            run_dirs: &["/tmp"],
            seed_name: None,
            startup: Duration::from_secs(30),
        },
    }
}

/// Connection variables the app needs for its databases. The address is always the sandbox's,
/// whatever `env` said. For a Python app (`drivers`) the scheme of what it said is kept,
/// because it names the library that connects, and nothing else of it.
pub(crate) fn app_env(specs: &[ServiceSpec], env: &mut BTreeMap<String, String>, drivers: bool) {
    for spec in specs {
        let service = definition(spec.kind);
        if !spec.env.is_empty() {
            let url = match drivers {
                true => with_scheme(spec.kind, env.get(&spec.env), service.url),
                false => service.url.to_owned(),
            };
            env.insert(spec.env.clone(), url);
        }
        // `new Pool()` with no arguments reads these.
        if spec.kind == ServiceKind::Postgres {
            for (name, value) in [
                ("PGHOST", "postgres"),
                ("PGPORT", "5432"),
                ("PGUSER", USER),
                ("PGPASSWORD", PASSWORD),
                ("PGDATABASE", DATABASE),
            ] {
                env.entry(name.to_owned())
                    .or_insert_with(|| value.to_owned());
            }
        }
    }
}

/// `url` with the scheme of `said`, if that is one of this database, such as
/// `postgresql+asyncpg`. Otherwise the scheme that SQLAlchemy and the drivers take.
fn with_scheme(kind: ServiceKind, said: Option<&String>, url: &str) -> String {
    let (usual, rest) = url.split_once("://").unwrap_or(("", url));
    let (usual, known): (&str, &[&str]) = match kind {
        // SQLAlchemy refuses `postgres://`.
        ServiceKind::Postgres => ("postgresql", &["postgresql", "postgres"]),
        ServiceKind::Mysql => (usual, &["mysql", "mariadb"]),
        ServiceKind::Mongo | ServiceKind::Redis => (usual, &[]),
    };
    let of_this = |scheme: &&str| {
        let (name, driver) = scheme.split_once('+').unwrap_or((scheme, "driver"));
        let plain = |c: char| c.is_ascii_alphanumeric() || c == '_';
        known.contains(&name) && !driver.is_empty() && driver.chars().all(plain)
    };
    let said = said.and_then(|value| value.split_once("://"));
    let scheme = said.map(|(scheme, _)| scheme).filter(of_this);
    format!("{}://{rest}", scheme.unwrap_or(usual))
}

/// What the container may write to, all of it in memory and bounded.
fn tmpfs(service: &Service, seeded: bool) -> Vec<(String, String)> {
    let data = service
        .data_dirs
        .iter()
        .map(|d| ((*d).to_owned(), "rw,nosuid,nodev,size=768m".to_owned()));
    let run = service.run_dirs.iter().map(|d| {
        (
            (*d).to_owned(),
            "rw,nosuid,nodev,noexec,size=64m".to_owned(),
        )
    });
    let seed = seeded.then(|| {
        (
            SEED_DIR.to_owned(),
            "rw,nosuid,nodev,noexec,size=32m,mode=755".to_owned(),
        )
    });
    data.chain(run).chain(seed).collect()
}

pub(crate) struct Seed {
    data: Vec<u8>,
    target: String,
}

/// Creates the container, without starting it. With a seed, its entrypoint then waits
/// until `plant` has put the file there.
pub(crate) async fn create(
    docker: &Docker,
    owner: Owner<'_>,
    network: &str,
    spec: &ServiceSpec,
    root: &Path,
    lifetime: Duration,
) -> Result<(String, Option<Seed>)> {
    let service = definition(spec.kind);
    let name = format!("proofcell-{}-{}", owner.sandbox, service.role);
    let seed = match (&spec.seed, service.seed_name) {
        (Some(seed), Some(file)) => Some(Seed {
            data: read_seed(root, seed)?,
            target: format!("{SEED_DIR}/{file}"),
        }),
        _ => None,
    };
    let lifetime = lifetime.as_secs().to_string();
    let mut entrypoint = vec!["sh", "-c", LIMITED, &lifetime];
    if seed.is_some() {
        entrypoint.extend(["sh", "-c", WAIT_FOR_SEED, "sh"]);
    }
    entrypoint.push(service.entrypoint);
    docker::create(
        docker,
        owner,
        ContainerSpec {
            name: name.clone(),
            image: service.image.to_owned(),
            network: network.to_owned(),
            aliases: vec![service.role.to_owned()],
            entrypoint: Some(entrypoint.into_iter().map(str::to_owned).collect()),
            cmd: service.cmd.iter().map(|c| (*c).to_owned()).collect(),
            env: service
                .env
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect(),
            memory: service.memory,
            cpus: 1.0,
            pids: 256,
            // What the official entrypoints need to prepare their folders and drop to
            // their own user.
            cap_add: ["CHOWN", "DAC_OVERRIDE", "FOWNER", "SETGID", "SETUID"]
                .map(str::to_owned)
                .to_vec(),
            read_only: true,
            tmpfs: tmpfs(&service, seed.is_some()),
            keep_logs: true,
            ..Default::default()
        },
    )
    .await?;
    Ok((name, seed))
}

/// Puts the seed file into the started container and lets its entrypoint go on.
pub(crate) async fn plant(docker: &Docker, name: &str, seed: &Seed) -> Result<()> {
    docker::upload(docker, name, &seed.target, &seed.data, SEED_READY)
        .await
        .context("copy the seed file into the database")
}

fn read_seed(root: &Path, seed: &str) -> Result<Vec<u8>> {
    let root = root.canonicalize().context("project folder")?;
    let path = root
        .join(seed)
        .canonicalize()
        .with_context(|| format!("seed file {seed} is missing"))?;
    ensure!(
        path.starts_with(&root) && path.is_file(),
        "seed file {seed} is outside the project"
    );
    let real = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_lowercase();
    ensure!(
        !(real.starts_with(".env") || real.ends_with(".pem") || real.ends_with(".key")),
        "seed file {seed} is really a secret file"
    );
    ensure!(
        path.metadata()?.len() <= MAX_SEED_BYTES,
        "seed file {seed} is too large"
    );
    let data = std::fs::read(path).with_context(|| format!("read {seed}"))?;
    ensure!(
        !data.windows(16).any(|w| w == b"PRIVATE KEY-----"),
        "seed file {seed} holds a private key"
    );
    Ok(data)
}

#[cfg(test)]
mod address_tests {
    use super::*;

    fn address(kind: ServiceKind, said: Option<&str>, drivers: bool) -> String {
        let spec = ServiceSpec {
            kind,
            env: "DATABASE_URL".to_owned(),
            seed: None,
        };
        let said = said.map(|v| ("DATABASE_URL".to_owned(), v.to_owned()));
        let mut env: BTreeMap<String, String> = said.into_iter().collect();
        app_env(std::slice::from_ref(&spec), &mut env, drivers);
        env["DATABASE_URL"].clone()
    }

    #[test]
    fn only_the_sandbox_address_reaches_the_app() {
        use ServiceKind::{Mysql, Postgres};
        let at = "://proofcell:proofcell-fake@postgres:5432/app";
        for (said, scheme) in [
            (
                Some("postgresql+asyncpg://me:s3cret@db.prod/x"),
                "postgresql+asyncpg",
            ),
            (Some("postgres://me:s3cret@db.prod/x"), "postgres"),
            (Some("sqlite:///./x.db"), "postgresql"),
            (Some("s3cret"), "postgresql"),
            (Some("postgresql+s3cret@x://y"), "postgresql"),
            (None, "postgresql"),
        ] {
            assert_eq!(address(Postgres, said, true), format!("{scheme}{at}"));
        }
        let mysql = address(Mysql, Some("mysql+pymysql://me:s3cret@db/x"), true);
        assert_eq!(
            mysql,
            "mysql+pymysql://proofcell:proofcell-fake@mysql:3306/app"
        );
        // Node: the sandbox's own form, as before.
        let node = address(Postgres, Some("postgresql://me:s3cret@db/x"), false);
        assert_eq!(node, format!("postgres{at}"));
    }
}
