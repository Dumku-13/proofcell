//! The dependency map shown to the user, with an honest status for every node.

use crate::analysis::Analysis;
use crate::select::{LOADS_DRIVERS, Selection, asset_names, fake_env, names_file, names_from_root};
use crate::usage::Usage;
use pc_core::{DependencyGraph, Endpoint, GraphEdge, GraphNode, NodeKind, NodeStatus, ServiceKind};
use std::collections::{BTreeMap, BTreeSet};

/// Libraries that only do something with a remote service.
const REMOTE_SDKS: [(&str, &str); 12] = [
    ("stripe", "Stripe"),
    ("@sendgrid/mail", "SendGrid"),
    ("nodemailer", "email server"),
    ("twilio", "Twilio"),
    ("aws-sdk", "AWS"),
    ("@aws-sdk/client-s3", "AWS S3"),
    ("firebase-admin", "Firebase"),
    ("openai", "OpenAI"),
    ("@anthropic-ai/sdk", "Anthropic"),
    ("@slack/web-api", "Slack"),
    ("cloudinary", "Cloudinary"),
    ("@supabase/supabase-js", "Supabase"),
];

/// Libraries for a server the sandbox does not run.
const NOT_PROVIDED: [(&str, &str); 6] = [
    ("amqplib", "RabbitMQ"),
    ("kafkajs", "Kafka"),
    ("@elastic/elasticsearch", "Elasticsearch"),
    ("nats", "NATS"),
    ("mqtt", "MQTT broker"),
    ("cassandra-driver", "Cassandra"),
];

#[derive(Default)]
pub(crate) struct Builder {
    pub graph: DependencyGraph,
    pub ids: BTreeSet<String>,
    edges: BTreeSet<(String, String, &'static str)>,
    pub used: BTreeSet<String>,
    /// Nodes for which it is not told whether the endpoint uses them.
    pub unsaid: BTreeSet<String>,
}

impl Builder {
    pub fn node(
        &mut self,
        kind: NodeKind,
        prefix: &str,
        label: &str,
        status: NodeStatus,
        file: Option<&str>,
        note: Option<String>,
    ) -> String {
        let id = format!("{prefix}:{label}");
        if self.ids.insert(id.clone()) {
            self.graph.nodes.push(GraphNode {
                id: id.clone(),
                kind,
                label: label.to_owned(),
                status,
                file: file.map(str::to_owned),
                note,
                used_by_endpoint: None,
                use_uncertain: false,
            });
        }
        id
    }

    pub fn mark(&mut self, id: &str, used: bool) {
        if used {
            self.used.insert(id.to_owned());
        }
    }

    pub fn edge(&mut self, from: &str, to: &str, kind: &'static str) {
        if from != to && self.edges.insert((from.to_owned(), to.to_owned(), kind)) {
            self.graph.edges.push(GraphEdge {
                from: from.to_owned(),
                to: to.to_owned(),
                kind: kind.to_owned(),
            });
        }
    }
}

pub(crate) fn file_id(path: &str) -> String {
    format!("file:{path}")
}

pub(crate) fn build(
    analysis: &Analysis,
    selection: &Selection,
    endpoint: &Endpoint,
    usage: &Usage,
) -> DependencyGraph {
    let mut b = Builder::default();
    let root = b.node(
        NodeKind::Endpoint,
        "endpoint",
        &endpoint.id,
        NodeStatus::Real,
        Some(&endpoint.file),
        usage.unknown.map(|why| {
            format!("everything the app loads is counted as used by this endpoint: {why}")
        }),
    );
    b.mark(&root, true);

    for path in &selection.sources {
        let note = (*path == selection.entry).then(|| "entry file".to_owned());
        let id = b.node(
            NodeKind::File,
            "file",
            path,
            NodeStatus::Real,
            Some(path),
            note,
        );
        b.mark(&id, usage.files.contains(path));
    }
    for path in &selection.stubbed {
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
        b.edge(&file_id(&selection.entry), &id, "reads");
        b.unsaid.insert(id);
    }

    // What a file the app reads is called, as far as the code the endpoint uses says it.
    let whole_strings = usage
        .whole
        .iter()
        .filter_map(|p| analysis.id_of(p))
        .flat_map(|id| &analysis.facts[id].strings);
    let written = usage.names.iter().chain(whole_strings);
    let mut names = asset_names(written.map(String::as_str));
    if usage.renders {
        names.insert("views");
    }
    let settings = usage.packages.contains("config");
    let read = |path: &str| {
        usage.any_asset
            || usage.files.contains(path)
            || if usage.exact {
                names_from_root(&names, path)
            } else {
                names_file(&names, path)
            }
            || (settings && path.starts_with("config/"))
    };

    // Imported assets one by one, the rest grouped by folder.
    let imported: BTreeSet<&String> = selection
        .sources
        .iter()
        .filter_map(|p| analysis.id_of(p))
        .flat_map(|id| &analysis.facts[id].files)
        .collect();
    let mut folders: BTreeMap<&str, (u32, bool)> = BTreeMap::new();
    for path in &selection.assets {
        if imported.contains(path) {
            let id = b.node(
                NodeKind::File,
                "file",
                path,
                NodeStatus::Real,
                Some(path),
                None,
            );
            b.mark(&id, read(path));
        } else if let Some((dir, _)) = path.rsplit_once('/') {
            let folder = folders.entry(dir).or_default();
            folder.0 += 1;
            folder.1 |= read(path);
        } else {
            // At the top of the project: a file, not a folder of one.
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
            b.mark(&id, read(path));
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

    let env = fake_env(analysis, selection);
    let requested: BTreeSet<&String> = selection
        .sources
        .iter()
        .filter_map(|p| analysis.id_of(p))
        .flat_map(|id| &analysis.facts[id].hosts.requested)
        .collect();
    for path in &selection.sources {
        let Some(id) = analysis.id_of(path) else {
            continue;
        };
        let facts = &analysis.facts[id];
        let from = file_id(path);
        let whole = usage.whole.contains(path);
        for target in &facts.files {
            if b.ids.contains(&file_id(target)) {
                b.edge(&from, &file_id(target), "imports");
            }
        }
        for spec in &facts.unresolved {
            let to = b.node(
                NodeKind::File,
                "file",
                spec,
                NodeStatus::Missing,
                None,
                Some(format!("imported by {path} but not found in the project")),
            );
            b.edge(&from, &to, "imports");
            b.mark(&to, whole);
        }
        for read in &facts.reads {
            if selection.placeholders.contains(read) {
                b.edge(&from, &file_id(read), "reads");
            } else if selection.missing.contains(read) {
                let note = format!(
                    "read by {path} but not found in the project. If a build makes it, build the \
                     project first, or name it under \"placeholders\" in proofcell.json to have a \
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
                b.mark(&to, whole || usage.reads.contains(read));
            }
        }
        for name in &facts.packages {
            let missing = selection.undeclared.contains(name);
            let refused = selection.refused.get(name);
            if !missing && refused.is_none() && !selection.packages.contains(name) {
                continue;
            }
            let stand_in = crate::STAND_INS.iter().find(|(n, _)| n == name);
            let (status, note) = if let Some((_, why)) = stand_in {
                (NodeStatus::Mocked, (*why).to_owned())
            } else if let Some(reason) = refused {
                (NodeStatus::Missing, format!("not installed: {reason}"))
            } else if missing {
                (
                    NodeStatus::Missing,
                    "imported but not declared in package.json, so not installed".to_owned(),
                )
            } else {
                (
                    NodeStatus::Real,
                    "installed from the npm registry without running install scripts".to_owned(),
                )
            };
            let to = b.node(NodeKind::Package, "package", name, status, None, Some(note));
            b.edge(&from, &to, "imports");
            b.mark(&to, usage.packages.contains(name));
        }
        for name in facts.env.keys() {
            let given = analysis.config.env.contains_key(name);
            let (status, note) = if given {
                (NodeStatus::Mocked, "value from proofcell.json")
            } else if !env.contains_key(name) {
                let note = "not set by Proofcell: as the sandbox's system has it, or unset";
                (NodeStatus::Real, note)
            } else if env.get(name).is_some_and(|v| v.starts_with("pc-fake")) {
                let note = "made-up value; the real one is never read";
                (NodeStatus::Mocked, note)
            } else {
                let note = "set for the sandbox; the real value is never read";
                (NodeStatus::Mocked, note)
            };
            let note = Some(note.to_owned());
            let to = b.node(NodeKind::Env, "env", name, status, None, note);
            b.edge(&from, &to, "reads");
            b.mark(&to, usage.env.contains(name));
        }
        let kept = facts.hosts.named.iter();
        let kept = kept.filter(|(name, _)| requested.contains(name));
        for host in facts.hosts.direct.iter().chain(kept.map(|(_, host)| host)) {
            let to = b.node(
                NodeKind::Service,
                "service",
                host,
                NodeStatus::Missing,
                None,
                Some("the sandbox has no internet; calls to it fail".to_owned()),
            );
            b.edge(&from, &to, "queries");
            let written = usage.strings.iter().any(|s| s.contains(host.as_str()));
            let in_part = usage.files.contains(path) && written;
            b.mark(&to, whole || in_part);
        }
        let remote = REMOTE_SDKS.map(|s| (s, "the sandbox has no internet; calls to it fail"));
        let local = NOT_PROVIDED.map(|s| (s, "the sandbox does not run one; calls to it fail"));
        for ((package, label), note) in remote.into_iter().chain(local) {
            if facts.packages.contains(package) {
                let to = b.node(
                    NodeKind::Service,
                    "service",
                    label,
                    NodeStatus::Missing,
                    None,
                    Some(note.to_owned()),
                );
                b.edge(&from, &to, "queries");
                b.mark(&to, usage.packages.contains(package));
            }
        }
        let embedded = [
            ("SQLite", facts.builtins.contains("sqlite")),
            (
                "SQLite",
                facts.packages.contains("sqlite3") || facts.packages.contains("better-sqlite3"),
            ),
        ];
        for (label, used) in embedded {
            if used {
                let to = b.node(
                    NodeKind::Database,
                    "database",
                    label,
                    NodeStatus::Real,
                    None,
                    Some("runs inside the app, starting from what the code creates".to_owned()),
                );
                b.edge(&from, &to, "queries");
                let asked = usage.builtins.contains("sqlite")
                    || usage.packages.contains("sqlite3")
                    || usage.packages.contains("better-sqlite3");
                b.mark(&to, whole || asked);
            }
        }
    }

    for service in &selection.services {
        let (label, drivers): (&str, &[&str]) = match service.kind {
            ServiceKind::Postgres => ("PostgreSQL", &["pg", "pg-promise", "postgres"]),
            ServiceKind::Mysql => ("MySQL", &["mysql", "mysql2", "mariadb"]),
            ServiceKind::Mongo => ("MongoDB", &["mongodb", "mongoose"]),
            ServiceKind::Redis => ("Redis", &["redis", "ioredis", "bull", "bullmq"]),
        };
        let data = match &service.seed {
            Some(seed) => format!("filled from {seed}"),
            None if service.kind == ServiceKind::Redis => "starts empty".to_owned(),
            None => "starts empty: no seed file, so expected tables may be missing".to_owned(),
        };
        let to = b.node(
            NodeKind::Database,
            "database",
            label,
            NodeStatus::Mocked,
            service.seed.as_deref(),
            Some(format!(
                "disposable server in the sandbox with fake credentials; {data}"
            )),
        );
        // Also through a library that loads the driver by name.
        let asked = usage
            .packages
            .iter()
            .any(|p| drivers.contains(&p.as_str()) || LOADS_DRIVERS.contains(&p.as_str()));
        b.mark(&to, asked);
        let mut used = false;
        for path in &selection.sources {
            if let Some(id) = analysis.id_of(path)
                && drivers
                    .iter()
                    .any(|d| analysis.facts[id].packages.contains(*d))
            {
                b.edge(&file_id(path), &to, "queries");
                used = true;
            }
        }
        if !used {
            b.edge(&file_id(&selection.entry), &to, "queries");
        }
    }
    // A stand-in is shown also when only a library loads the package.
    let orm = usage
        .packages
        .iter()
        .any(|p| LOADS_DRIVERS.contains(&p.as_str()));
    for (name, why) in crate::STAND_INS {
        if !selection.packages.contains(name) {
            continue;
        }
        let entry = file_id(&selection.entry);
        let why = Some(why.to_owned());
        let to = b.node(
            NodeKind::Package,
            "package",
            name,
            NodeStatus::Mocked,
            None,
            why,
        );
        b.edge(&entry, &to, "imports");
        b.mark(&to, orm || usage.packages.contains(name));
        if name == "sqlite3" {
            let note = "runs inside the app, starting from what the code creates";
            let database = b.node(
                NodeKind::Database,
                "database",
                "SQLite",
                NodeStatus::Real,
                None,
                Some(note.to_owned()),
            );
            b.edge(&entry, &database, "queries");
        }
    }
    // An embedded database is there if a library that uses one is.
    if orm {
        b.mark("database:SQLite", true);
    }
    for node in &mut b.graph.nodes {
        if !b.unsaid.contains(&node.id) {
            let used = usage.unknown.is_some() || b.used.contains(&node.id);
            node.used_by_endpoint = Some(used);
        }
    }
    b.graph
}
