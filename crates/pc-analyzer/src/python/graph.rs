//! The dependency map of a Python endpoint, with an honest status for every node.

use super::Project;
use super::packages::package_of;
use super::routes::Route;
use super::select::Selection;
use super::usage::Usage;
use crate::graph::{Builder, file_id};
use pc_core::{DependencyGraph, NodeKind, NodeStatus, ServiceKind};
use std::collections::{BTreeMap, BTreeSet};

/// Libraries that only do something with a remote service.
const REMOTE_SDKS: [(&str, &str); 12] = [
    ("stripe", "Stripe"),
    ("sendgrid", "SendGrid"),
    ("smtplib", "email server"),
    ("aiosmtplib", "email server"),
    ("fastapi_mail", "email server"),
    ("emails", "email server"),
    ("twilio", "Twilio"),
    ("boto3", "AWS"),
    ("openai", "OpenAI"),
    ("anthropic", "Anthropic"),
    ("slack_sdk", "Slack"),
    ("firebase_admin", "Firebase"),
];

/// Libraries for a server the sandbox does not run.
const NOT_PROVIDED: [(&str, &str); 7] = [
    ("pika", "RabbitMQ"),
    ("aio_pika", "RabbitMQ"),
    ("kafka", "Kafka"),
    ("aiokafka", "Kafka"),
    ("elasticsearch", "Elasticsearch"),
    ("celery", "task queue worker"),
    ("minio", "object storage"),
];

struct Marks<'a> {
    usage: &'a Usage,
}

impl Marks<'_> {
    /// Whether the endpoint uses something that these files hold, and whether that is only
    /// because it is loaded.
    fn of(&self, files: &[usize]) -> (bool, bool) {
        if self.usage.unknown.is_some() {
            return (true, false);
        }
        let named = files.iter().any(|f| self.usage.named.contains(f));
        let loaded = files.iter().any(|f| self.usage.loaded.contains(f));
        (named || loaded, !named && loaded)
    }
}

fn set(builder: &mut Builder, uncertain: &mut BTreeSet<String>, id: &str, mark: (bool, bool)) {
    builder.mark(id, mark.0);
    if mark.1 {
        uncertain.insert(id.to_owned());
    }
}

pub(crate) fn build(
    project: &Project,
    selection: &Selection,
    route: &Route,
    usage: &Usage,
) -> DependencyGraph {
    let paths = &project.modules.paths;
    let marks = Marks { usage };
    let mut b = Builder::default();
    let mut uncertain: BTreeSet<String> = BTreeSet::new();
    let endpoint = &route.endpoint;
    let root = b.node(
        NodeKind::Endpoint,
        "endpoint",
        &endpoint.id,
        NodeStatus::Real,
        Some(&endpoint.file),
        note_of(usage.unknown, &route.gaps, &project.gaps),
    );
    b.mark(&root, true);

    for id in &selection.sources {
        let path = &paths[*id];
        let note =
            (*path == selection.entry).then(|| format!("entry file, served as {}", selection.asgi));
        let node = b.node(
            NodeKind::File,
            "file",
            path,
            NodeStatus::Real,
            Some(path),
            note,
        );
        // Where it is registered and served belongs to it.
        let serves = route.chain_files.contains(id) || *path == selection.entry;
        let mark = if serves {
            (true, false)
        } else {
            marks.of(&[*id])
        };
        set(&mut b, &mut uncertain, &node, mark);
    }
    for id in &selection.stubbed {
        let path = &paths[*id];
        b.node(
            NodeKind::File,
            "file",
            path,
            NodeStatus::Mocked,
            Some(path),
            Some("other routes: replaced by an empty router".to_owned()),
        );
    }
    b.edge(&root, &file_id(&endpoint.file), "handles");
    for id in &selection.sources {
        for target in &project.facts[*id].files {
            let to = file_id(&paths[*target]);
            if b.ids.contains(&to) {
                b.edge(&file_id(&paths[*id]), &to, "imports");
            }
        }
    }
    let entry = file_id(&selection.entry);
    for path in &selection.placeholders {
        let note = format!("{}, as proofcell.json asks", crate::placeholder(path).1);
        let id = b.node(
            NodeKind::File,
            "file",
            path,
            NodeStatus::Mocked,
            None,
            Some(note),
        );
        b.edge(&entry, &id, "reads");
        b.unsaid.insert(id);
    }

    // Files that are not Python, grouped by folder.
    let mut folders: BTreeMap<&str, (u32, bool)> = BTreeMap::new();
    let named = |path: &str| {
        usage.unknown.is_some() || {
            let name = path.rsplit('/').next().unwrap_or(path);
            let folder = path.rsplit_once('/').map_or("", |(dir, _)| dir);
            let folder = folder.rsplit('/').next().unwrap_or(folder);
            usage.text.contains(name)
                || (!folder.is_empty()
                    && (usage.text.contains(folder) || usage.text.contains("TemplateResponse")))
        }
    };
    for path in &selection.assets {
        match path.rsplit_once('/') {
            Some((dir, _)) => {
                let folder = folders.entry(dir).or_default();
                folder.0 += 1;
                folder.1 |= named(path);
            }
            None => {
                let note = Some("read at run time".to_owned());
                let id = b.node(
                    NodeKind::File,
                    "file",
                    path,
                    NodeStatus::Real,
                    Some(path),
                    note,
                );
                b.edge(&root, &id, "reads");
                b.mark(&id, named(path));
            }
        }
    }
    for (dir, (count, used)) in folders {
        let id = b.node(
            NodeKind::File,
            "file",
            dir,
            NodeStatus::Real,
            None,
            Some(format!("{count} file(s) the code reads at run time")),
        );
        b.edge(&root, &id, "reads");
        b.mark(&id, used);
    }

    for id in &selection.sources {
        let facts = &project.facts[*id];
        let path = &paths[*id];
        let from = file_id(path);
        let mark = marks.of(&[*id]);
        for written in &facts.unresolved {
            let note = format!("imported by {path} but not found in the project");
            let to = b.node(
                NodeKind::File,
                "file",
                written,
                NodeStatus::Missing,
                None,
                Some(note),
            );
            b.edge(&from, &to, "imports");
            set(&mut b, &mut uncertain, &to, mark);
        }
        for read in &facts.reads {
            if selection.placeholders.contains(read) {
                b.edge(&from, &file_id(read), "reads");
            } else if selection.missing.contains(read) {
                let note = format!(
                    "read by {path} but not found in the project. If something makes it, make \
                     it first, or name it under \"placeholders\" in proofcell.json to have a \
                     stand-in made: {}",
                    crate::placeholder(read).1
                );
                let to = b.node(
                    NodeKind::File,
                    "file",
                    read,
                    NodeStatus::Missing,
                    None,
                    Some(note),
                );
                b.edge(&from, &to, "reads");
                set(&mut b, &mut uncertain, &to, mark);
            }
        }
        for name in facts.env.keys() {
            let value = selection.env.get(name);
            let (status, note) = if project.config.env.contains_key(name) {
                (NodeStatus::Mocked, "value from proofcell.json")
            } else {
                match value {
                    None => (
                        NodeStatus::Real,
                        "not set by Proofcell: the code's own default applies",
                    ),
                    Some(v) if v.starts_with("pc-fake") => (
                        NodeStatus::Mocked,
                        "made-up value; the real one is never read",
                    ),
                    Some(_) => (
                        NodeStatus::Mocked,
                        "set for the sandbox; the real value is never read",
                    ),
                }
            };
            let to = b.node(
                NodeKind::Env,
                "env",
                name,
                status,
                None,
                Some(note.to_owned()),
            );
            b.edge(&from, &to, "reads");
            // By the name in the code, or by the field of a settings class.
            let spoken = usage.text.contains(name.as_str())
                || usage.text.contains(&format!(".{}", name.to_lowercase()));
            let mark = match (spoken, mark) {
                (true, (true, _)) => (true, false),
                (_, (true, _)) => (true, true),
                (_, unused) => unused,
            };
            set(&mut b, &mut uncertain, &to, mark);
        }
        for host in &facts.hosts {
            let to = b.node(
                NodeKind::Service,
                "service",
                host,
                NodeStatus::Missing,
                None,
                Some("the sandbox has no internet; calls to it fail".to_owned()),
            );
            b.edge(&from, &to, "queries");
            set(&mut b, &mut uncertain, &to, mark);
        }
        let remote = REMOTE_SDKS.map(|s| (s, "the sandbox has no internet; calls to it fail"));
        let local = NOT_PROVIDED.map(|s| (s, "the sandbox does not run one; calls to it fail"));
        for dotted in &facts.packages {
            let top = dotted.split('.').next().unwrap_or(dotted);
            let by_name = usage.packages.contains(dotted);
            let mark = match mark {
                (true, _) => (true, !by_name && usage.unknown.is_none()),
                unused => unused,
            };
            for ((package, label), note) in remote.into_iter().chain(local) {
                if top == package {
                    let to = b.node(
                        NodeKind::Service,
                        "service",
                        label,
                        NodeStatus::Missing,
                        None,
                        Some(note.to_owned()),
                    );
                    b.edge(&from, &to, "queries");
                    set(&mut b, &mut uncertain, &to, mark);
                }
            }
            if matches!(top, "sqlite3" | "aiosqlite") {
                sqlite(&mut b, &mut uncertain, &from, mark);
            }
            let Some(package) = package_of(dotted, &selection.declared) else {
                continue;
            };
            let (status, note) = if let Some(reason) = selection.not_installed.get(&package) {
                (NodeStatus::Missing, (*reason).to_owned())
            } else if selection.packages.contains(&package) {
                (NodeStatus::Real, INSTALLED.to_owned())
            } else {
                continue;
            };
            let to = b.node(
                NodeKind::Package,
                "package",
                &package,
                status,
                None,
                Some(note),
            );
            b.edge(&from, &to, "imports");
            set(&mut b, &mut uncertain, &to, mark);
        }
        if facts.strings.iter().any(|s| s.starts_with("sqlite")) {
            sqlite(&mut b, &mut uncertain, &from, mark);
        }
    }
    // What nothing imports and the app cannot run without.
    for package in &selection.packages {
        let id = format!("package:{package}");
        if !b.ids.contains(&id) {
            let to = b.node(
                NodeKind::Package,
                "package",
                package,
                NodeStatus::Real,
                None,
                Some(format!(
                    "{INSTALLED}; loaded by name, not imported by the project"
                )),
            );
            b.edge(&entry, &to, "imports");
            b.unsaid.insert(to);
        }
    }

    for service in &selection.services {
        let (label, drivers): (&str, &[&str]) = match service.kind {
            ServiceKind::Postgres => ("PostgreSQL", &["psycopg", "psycopg2", "asyncpg"]),
            ServiceKind::Mysql => ("MySQL", &["pymysql", "aiomysql", "MySQLdb", "mysql"]),
            ServiceKind::Mongo => ("MongoDB", &["pymongo", "motor", "beanie", "mongoengine"]),
            ServiceKind::Redis => ("Redis", &["redis", "aioredis"]),
        };
        let data = match &service.seed {
            Some(seed) => format!("filled from {seed}"),
            None if service.kind == ServiceKind::Redis => "starts empty".to_owned(),
            None => "starts empty: no seed file, so expected tables may be missing".to_owned(),
        };
        let note = format!("disposable server in the sandbox with fake credentials; {data}");
        let to = b.node(
            NodeKind::Database,
            "database",
            label,
            NodeStatus::Mocked,
            service.seed.as_deref(),
            Some(note),
        );
        let relational = matches!(service.kind, ServiceKind::Postgres | ServiceKind::Mysql);
        let users: Vec<usize> = selection
            .sources
            .iter()
            .copied()
            .filter(|id| {
                project.facts[*id].packages.iter().any(|p| {
                    let top = p.split('.').next().unwrap_or(p);
                    drivers.contains(&top)
                        || (relational && matches!(top, "sqlalchemy" | "sqlmodel" | "tortoise"))
                })
            })
            .collect();
        for user in &users {
            b.edge(&file_id(&paths[*user]), &to, "queries");
        }
        if users.is_empty() {
            b.edge(&entry, &to, "queries");
        }
        // The files that connect, or the endpoint refers to what comes from a library of it.
        let mark = marks.of(&users);
        set(&mut b, &mut uncertain, &to, mark);
    }

    for node in &mut b.graph.nodes {
        if !b.unsaid.contains(&node.id) {
            let used = usage.unknown.is_some() || b.used.contains(&node.id);
            node.used_by_endpoint = Some(used);
        }
    }
    // Where one file uses something for sure, it is not uncertain.
    for node in &mut b.graph.nodes {
        node.use_uncertain = node.used_by_endpoint == Some(true) && uncertain.contains(&node.id);
    }
    b.graph
}

/// What is to be said about the endpoint as a whole.
fn note_of(unknown: Option<&str>, own: &[String], project: &[String]) -> Option<String> {
    let unknown = unknown
        .map(|why| format!("everything the app loads is counted as used by this endpoint: {why}"));
    let mut said: Vec<String> = unknown.into_iter().collect();
    said.extend(own.iter().cloned());
    said.extend(project.iter().cloned());
    (!said.is_empty()).then(|| said.join("; "))
}

const INSTALLED: &str =
    "installed from pypi.org, from wheels only, so no code of the package runs while installing";

fn sqlite(b: &mut Builder, uncertain: &mut BTreeSet<String>, from: &str, mark: (bool, bool)) {
    let note = "runs inside the app, starting from what the code creates";
    let to = b.node(
        NodeKind::Database,
        "database",
        "SQLite",
        NodeStatus::Real,
        None,
        Some(note.to_owned()),
    );
    b.edge(from, &to, "queries");
    set(b, uncertain, &to, mark);
}
