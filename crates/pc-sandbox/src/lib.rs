//! A temporary, isolated copy of one endpoint of an app, and the only door into it.
//!
//! Layout of a sandbox: one Docker network with no route out, a gateway container the
//! host talks to over stdin/stdout, the app, and the databases it needs. Nothing is
//! published on the host and nothing of the host is mounted.

mod app;
mod docker;
mod gateway;
mod image;
mod python;
mod services;
mod tool;
mod watch;

pub use tool::{ToolOutput, ToolSpec, has_image, pull_image, run_tool};

use anyhow::{Context, Result, anyhow, bail, ensure};
use app::App;
use async_trait::async_trait;
use bollard::Docker;
use docker::{ContainerSpec, NODE_IMAGE, Owner, PYTHON_IMAGE};
use gateway::{Gateway, lock};
use image::ImageOwner;
use pc_core::{
    BuildPlan, Callback, Canary, CanaryKind, EventKind, EventSink, Guard, GuardError, HttpRequest,
    HttpResponse, ProjectConfig, SandboxContainer, SandboxInfo, SandboxState, Stack, Target,
    TargetError,
};
use serde_json::json;
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};
use watch::Watch;

/// Runs the command after `$1` until the host's uptime reaches `$1`, so that restarting
/// the container does not give it a new lifetime.
const UNTIL_DEADLINE: &str = r#"read -r up _ < /proc/uptime; left=$(($1 - ${up%.*})); shift
[ "$left" -gt 0 ] || exit 124
exec /usr/bin/timeout -s KILL "$left" "$@""#;
/// The app may write next to its own files, as it can where it normally runs. The image
/// stays read-only: `/app` is filled from `/srv` in memory at every start, so nothing the
/// app writes outlives it. Installed packages are not copied.
const FROM_A_COPY: &str = r#"for entry in /srv/* /srv/.[!.]* /srv/..?*; do
  [ -e "$entry" ] || continue
  if [ "${entry##*/}" = node_modules ]; then /bin/ln -s "$entry" /app/node_modules
  else /bin/cp -R "$entry" /app/ || exit 1; fi
done
cd /app || exit 1
"#;
const PRELOAD: &str = include_str!("../assets/preload.cjs");
const CALLBACK_HOST: &str = "callback.proofcell";
const CALLBACK_PORT: u16 = 9000;
const FILE_CANARY_PATH: &str = "/run/secrets/app_secret";
const ENV_CANARY_NAME: &str = "INTERNAL_API_SECRET";
/// Below the ten seconds callers wait, so that they get the answer and not silence.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(9);
/// Log lines and callbacks arrive a moment after the response they belong to.
const SETTLE: Duration = Duration::from_millis(150);
const MIB: i64 = 1024 * 1024;

pub struct SandboxSpec {
    pub id: String,
    /// Which Proofcell this belongs to; `cleanup_orphans` removes only its own.
    pub instance: String,
    /// The project the image belongs to, for `remove_images`.
    pub project: String,
    pub root: PathBuf,
    pub config: ProjectConfig,
    pub plan: BuildPlan,
}

/// Resource limits of the app container.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub memory_bytes: u64,
    pub cpus: f64,
    pub pids: u32,
    /// Every container stops by itself after this, even if this process is gone.
    pub lifetime: Duration,
    /// How long the app may take to start listening.
    pub startup: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            memory_bytes: 512 * MIB as u64,
            cpus: 1.0,
            pids: 128,
            lifetime: Duration::from_secs(15 * 60),
            startup: Duration::from_secs(90),
        }
    }
}

/// What `destroy` needs to report a sandbox it did not get a handle to.
type Known = HashMap<String, (Arc<dyn EventSink>, SandboxInfo)>;
static LIVE: LazyLock<Mutex<Known>> = LazyLock::new(Mutex::default);

pub struct Sandbox {
    id: String,
    guard: Guard,
    app: Arc<App>,
    canaries: Vec<Canary>,
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        self.guard.close(&self.id);
    }
}

/// Takes the sandbox out of scope again if `start` fails or is dropped.
struct Scope {
    guard: Guard,
    id: String,
    armed: bool,
}

impl Drop for Scope {
    fn drop(&mut self) {
        if self.armed {
            self.guard.close(&self.id);
        }
    }
}

fn valid_id(id: &str) -> bool {
    id.len() <= 64
        && id.starts_with(|c: char| c.is_ascii_alphanumeric())
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
}

fn publish(id: &str, sink: &Arc<dyn EventSink>, info: &SandboxInfo) {
    lock(&LIVE).insert(id.to_owned(), (sink.clone(), info.clone()));
    emit_info(sink.as_ref(), info);
}

fn emit_info(sink: &dyn EventSink, info: &SandboxInfo) {
    match serde_json::to_value(info) {
        Ok(data) => sink.emit(EventKind::Sandbox, data),
        Err(e) => tracing::error!("sandbox info: {e}"),
    }
}

impl Sandbox {
    pub async fn start(
        spec: SandboxSpec,
        guard: Guard,
        sink: Arc<dyn EventSink>,
    ) -> Result<Sandbox> {
        Self::start_with_limits(spec, guard, sink, Limits::default()).await
    }

    pub async fn start_with_limits(
        spec: SandboxSpec,
        guard: Guard,
        sink: Arc<dyn EventSink>,
        limits: Limits,
    ) -> Result<Sandbox> {
        ensure!(valid_id(&spec.id), "invalid sandbox id {:?}", spec.id);
        ensure!(
            valid_id(&spec.instance),
            "invalid instance {:?}",
            spec.instance
        );
        ensure!(
            valid_id(&spec.project),
            "invalid project {:?}",
            spec.project
        );
        let id = spec.id.clone();
        guard.open(&id)?;
        let mut scope = Scope {
            guard: guard.clone(),
            id: id.clone(),
            armed: true,
        };
        let mut info = SandboxInfo {
            id: id.clone(),
            state: SandboxState::Building,
            image: String::new(),
            network: String::new(),
            internet_access: false,
            user: String::new(),
            memory_limit_bytes: 0,
            cpu_limit: 0.0,
            pids_limit: 0,
            read_only_root: false,
            containers: Vec::new(),
            files_included: spec.plan.files.len() as u32,
            files_excluded: spec.plan.excluded,
            stubbed: spec.plan.stub_modules.clone(),
            mocked: Vec::new(),
        };
        publish(&id, &sink, &info);

        match launch(&spec, &guard, &sink, limits, &mut info).await {
            Ok(sandbox) => {
                scope.armed = false;
                Ok(sandbox)
            }
            Err(error) => {
                info.state = SandboxState::Failed;
                publish(&id, &sink, &info);
                // `failed` is the last word: removing the leftovers is not reported.
                lock(&LIVE).remove(&id);
                if let Err(cleanup) = destroy(&id).await {
                    sink.log("system", &format!("cleanup after the failure: {cleanup:#}"));
                }
                Err(error)
            }
        }
    }

    pub fn id(&self) -> &str {
        &self.id
    }
}

#[async_trait]
impl Target for Sandbox {
    async fn send(&self, request: &HttpRequest) -> Result<HttpResponse, TargetError> {
        self.guard
            .check(&self.id, &format!("{} {}", request.method, request.path))?;
        let method = request.method.as_str();
        if method.is_empty()
            || !method.bytes().all(|b| b.is_ascii_uppercase() || b == b'-')
            || method == "CONNECT"
        {
            return Err(TargetError::Other(format!("unsupported method {method:?}")));
        }
        if !request.path.starts_with('/')
            || request.path.contains(|c: char| c.is_control() || c == ' ')
        {
            return Err(TargetError::Other(
                "the path must start with / and be percent-encoded".to_owned(),
            ));
        }
        // Bring the app back first if an earlier request killed or stuck it.
        tokio::spawn(self.app.clone().recover())
            .await
            .map_err(|e| TargetError::Other(format!("restarting the app: {e}")))??;
        let message = json!({
            "op": "http",
            "method": request.method,
            "path": request.path,
            "headers": request.headers,
            "body": request.body,
            "timeout": REQUEST_TIMEOUT.as_millis() as u64,
        });
        let wait = REQUEST_TIMEOUT + Duration::from_secs(5);
        self.app.unanswered.store(true, Ordering::SeqCst);
        let reply = self.app.gateway.call(message, wait).await?;
        if reply["timeout"] == true {
            return Err(TargetError::Timeout);
        }
        if let Some(error) = reply["error"].as_str() {
            if let Some(died) = self.app.died().await {
                return Err(died);
            }
            self.app.unanswered.store(false, Ordering::SeqCst);
            return Err(
                if error.contains("ECONNREFUSED") || error.contains("ENOTFOUND") {
                    TargetError::Unreachable(error.to_owned())
                } else {
                    TargetError::Other(error.to_owned())
                },
            );
        }
        // Cut off by the app, not by our size limit.
        if reply["incomplete"] == true
            && let Some(died) = self.app.died().await
        {
            return Err(died);
        }
        self.app.unanswered.store(false, Ordering::SeqCst);
        Ok(HttpResponse {
            status: reply["status"].as_u64().unwrap_or_default() as u16,
            headers: serde_json::from_value(reply["headers"].clone()).unwrap_or_default(),
            body: reply["body"].as_str().unwrap_or_default().to_owned(),
            truncated: reply["truncated"] == true,
            duration_ms: reply["ms"].as_u64().unwrap_or_default(),
        })
    }

    async fn drain_logs(&self) -> Vec<String> {
        tokio::time::sleep(SETTLE).await;
        self.app.watch.drain()
    }

    fn canaries(&self) -> Vec<Canary> {
        self.canaries.clone()
    }

    fn callback_url(&self) -> Option<String> {
        Some(format!("http://{CALLBACK_HOST}:{CALLBACK_PORT}"))
    }

    async fn drain_callbacks(&self) -> Vec<Callback> {
        tokio::time::sleep(SETTLE).await;
        self.app.gateway.drain_callbacks()
    }
}

fn secret(kind: &str) -> String {
    format!("pcanary-{kind}-{}", uuid::Uuid::new_v4().simple())
}

/// Everything after the sandbox is in scope. The caller cleans up on failure.
async fn launch(
    spec: &SandboxSpec,
    guard: &Guard,
    sink: &Arc<dyn EventSink>,
    limits: Limits,
    info: &mut SandboxInfo,
) -> Result<Sandbox> {
    let id = spec.id.as_str();
    let docker = docker::connect()?;
    docker
        .ping()
        .await
        .context("cannot reach Docker; is Docker Desktop running?")?;

    // Build first: it needs the network and may take a while.
    docker::ensure_image(&docker, NODE_IMAGE, sink.as_ref()).await?;
    let fastapi = spec.plan.stack == Stack::Fastapi;
    let base_image = if fastapi { PYTHON_IMAGE } else { NODE_IMAGE };
    if fastapi {
        docker::ensure_image(&docker, base_image, sink.as_ref()).await?;
    }
    let base = docker::image_id(&docker, base_image).await?;
    let usual_port = if fastapi { 8000 } else { 3000 };
    let port = spec.config.port.unwrap_or(usual_port);
    let settings = json!({ "port": port, "entry": spec.plan.entry });
    let preload = PRELOAD.replace("__SETTINGS__", &settings.to_string());
    let images = ImageOwner {
        instance: &spec.instance,
        project: &spec.project,
    };
    let made_up = made_up(spec);
    let values = made_up.as_deref().map(|names| {
        format!("environment: made-up values for {names}. Set real-looking ones under \"env\" in proofcell.json if the app checks their form")
    });
    if let Some(line) = &values {
        sink.log("system", line);
    }
    // pip names what it cannot install one at a time, and fails.
    let mut given_up = python::Concessions::default();
    let (tag, typescript, scripted, missing) = loop {
        let context = image::context(
            &spec.root,
            &spec.plan,
            &preload,
            images,
            &base,
            &given_up,
            sink.as_ref(),
        )?;
        let (tag, typescript) = (context.app.tag.clone(), context.typescript);
        let (scripted, missing) = (context.scripted.clone(), context.missing.clone());
        info.mocked = not_the_real_thing(&context, values.as_deref());
        let (optional, locked) = (context.optional.clone(), context.locked.clone());
        let Err(error) = image::build(&docker, context, images, guard, sink.as_ref()).await else {
            break (tag, typescript, scripted, missing);
        };
        if !fastapi {
            return Err(error);
        }
        let said = format!("{error:#}");
        match given_up.after(&said, &locked, &optional) {
            Some(change) => sink.log("build", &change),
            None => {
                return Err(match python::without_wheel(&said) {
                    Some(name) => error.context(format!(
                        "pypi.org has no wheel of {name} that fits (or not this version), and the \
                         app cannot be built without it. Only wheels are installed, so that no \
                         code of a package runs during the install."
                    )),
                    None => error,
                });
            }
        }
    };
    for service in &spec.plan.services {
        let image = services::definition(service.kind).image;
        docker::ensure_image(&docker, image, sink.as_ref()).await?;
    }

    // The kill switch may have been engaged during the build.
    guard.check(id, "sandbox.start")?;
    info.state = SandboxState::Starting;
    info.image = tag.clone();
    publish(id, sink, info);

    let network = format!("proofcell-{id}");
    let owner = Owner {
        sandbox: id,
        instance: &spec.instance,
    };
    docker::create_network(&docker, &network, owner).await?;
    let lifetime = limits.lifetime.as_secs().to_string();

    let gateway_name = format!("proofcell-{id}-gateway");
    docker::create(
        &docker,
        owner,
        ContainerSpec {
            name: gateway_name.clone(),
            image: NODE_IMAGE.to_owned(),
            network: network.clone(),
            aliases: vec![CALLBACK_HOST.to_owned()],
            entrypoint: Some(
                ["/usr/bin/timeout", "-s", "KILL", &lifetime, "node", "-e"]
                    .map(str::to_owned)
                    .to_vec(),
            ),
            cmd: vec![gateway::SCRIPT.to_owned()],
            env: vec![
                format!("APP_PORT={port}"),
                format!("CALLBACK_PORT={CALLBACK_PORT}"),
            ],
            user: Some("node".to_owned()),
            memory: 192 * MIB,
            cpus: 0.5,
            pids: 64,
            read_only: true,
            stdin: true,
            // Its output is the data channel; it does not belong on disk.
            keep_logs: false,
            ..Default::default()
        },
    )
    .await?;
    let (gateway, ready) = Gateway::attach(&docker, &gateway_name).await?;
    docker::start(&docker, &gateway_name).await?;
    tokio::time::timeout(Duration::from_secs(20), ready)
        .await
        .context("the gateway did not start in time")?
        .context("the gateway stopped while starting")?;
    let gateway = Arc::new(gateway);
    let mut containers = vec![container(&gateway_name, "gateway", NODE_IMAGE)];

    for service in &spec.plan.services {
        guard.check(id, "sandbox.start")?;
        let definition = services::definition(service.kind);
        sink.log("system", &format!("starting {}", definition.role));
        let (name, seed) = services::create(
            &docker,
            owner,
            &network,
            service,
            &spec.root,
            limits.lifetime,
        )
        .await?;
        docker::start(&docker, &name).await?;
        if let Some(seed) = seed {
            services::plant(&docker, &name, &seed).await?;
        }
        wait_for(
            &docker,
            &gateway,
            &name,
            (definition.role, definition.port),
            definition.startup,
            (guard, sink.as_ref()),
        )
        .await?;
        containers.push(container(&name, definition.role, definition.image));
    }

    // Planned fake values and canaries. Nothing of this process's environment.
    let mut env: BTreeMap<String, String> = spec.plan.env.clone();
    env.extend(spec.config.env.clone());
    services::app_env(&spec.plan.services, &mut env, fastapi);
    let env_canary = secret("env");
    let env_canary_name = if env.contains_key(ENV_CANARY_NAME) {
        "PROOFCELL_CANARY"
    } else {
        ENV_CANARY_NAME
    };
    let file_canary = secret("file");
    env.insert(env_canary_name.to_owned(), env_canary.clone());
    env.insert("PORT".to_owned(), port.to_string());

    let (command, user) = if fastapi {
        let asgi = spec.plan.asgi.as_deref().context("the plan names no app")?;
        let app_dir = python::app_dir(&spec.plan.entry, asgi)?;
        env.insert("PYTHONDONTWRITEBYTECODE".to_owned(), "1".to_owned());
        env.insert("PYTHONUNBUFFERED".to_owned(), "1".to_owned());
        // No access log: what is in the log is what the app said, as for Node.
        let port = port.to_string();
        let command = [
            "/usr/local/bin/python",
            "-m",
            "uvicorn",
            asgi,
            "--host",
            "0.0.0.0",
            "--port",
            &port,
            "--no-access-log",
            "--app-dir",
            &app_dir,
        ];
        (command.map(str::to_owned).to_vec(), python::USER)
    } else {
        let mut command = vec![
            "node".to_owned(),
            "--require".to_owned(),
            "/pc/preload.cjs".to_owned(),
        ];
        if typescript {
            command.extend([
                "--import".to_owned(),
                "file:///pc-tools/node_modules/tsx/dist/loader.mjs".to_owned(),
            ]);
        }
        command.push(format!("/app/{}", spec.plan.entry));
        (command, "node")
    };

    guard.check(id, "sandbox.start")?;
    let deadline = (gateway.uptime().await? + limits.lifetime.as_secs()).to_string();
    let app = format!("proofcell-{id}-app");
    docker::create(
        &docker,
        owner,
        ContainerSpec {
            name: app.clone(),
            image: tag.clone(),
            network: network.clone(),
            aliases: vec!["app".to_owned()],
            entrypoint: Some(
                [
                    "/bin/sh",
                    "-c",
                    &format!("{FROM_A_COPY}{UNTIL_DEADLINE}"),
                    "sh",
                    &deadline,
                ]
                .map(str::to_owned)
                .to_vec(),
            ),
            cmd: command,
            env: env.iter().map(|(k, v)| format!("{k}={v}")).collect(),
            user: Some(user.to_owned()),
            working_dir: Some("/app".to_owned()),
            memory: limits.memory_bytes as i64,
            cpus: limits.cpus,
            pids: i64::from(limits.pids),
            read_only: true,
            tmpfs: vec![
                ("/tmp".to_owned(), "rw,noexec,nosuid,size=64m".to_owned()),
                (
                    "/app".to_owned(),
                    "rw,noexec,nosuid,size=256m,mode=0755,uid=1000,gid=1000".to_owned(),
                ),
                (
                    "/run/secrets".to_owned(),
                    "rw,noexec,nosuid,size=1m,mode=0700,uid=1000,gid=1000".to_owned(),
                ),
            ],
            keep_logs: true,
            ..Default::default()
        },
    )
    .await?;
    docker::start(&docker, &app).await?;
    let born = Instant::now();
    let watch = Watch::start(docker.clone(), app.clone(), sink.clone());
    let waited = wait_for(
        &docker,
        &gateway,
        &app,
        ("app", port),
        limits.startup,
        (guard, sink.as_ref()),
    )
    .await;
    if let Err(error) = waited {
        let said = docker::last_log_lines(&docker, &app, 200).await;
        let said = format!("{said}\n{error:#}");
        let error = match image::blocked_script(&said, &scripted) {
            Some(name) => anyhow!(
                "the app cannot start without {name}, which needs an install script. Install \
                 scripts are never run (one would run the package's code with network access \
                 during the install), so its native part is missing, and there is no stand-in \
                 for it. The app's own output is in the log."
            ),
            None => match image::missing_files(&said) {
                missing if missing.is_empty() => error,
                missing => anyhow!("{error:#}\n\n{}", about_missing(&missing)),
            },
        };
        let error = if !missing.is_empty() && said.contains("ModuleNotFoundError") {
            anyhow!(
                "{error:#}\n\nNot installed in the sandbox: {}. The log says why for each.",
                missing
                    .iter()
                    .map(|(name, _)| name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        } else {
            error
        };
        return Err(match &made_up {
            // Said last: a value of the wrong form is a common reason not to start.
            Some(names) => anyhow!(
                "{error:#}\n\nThe app was given made-up values for {names}. If it checks their \
                 form, set them under \"env\" in proofcell.json."
            ),
            None => error,
        });
    }
    docker::write_file(&docker, &app, FILE_CANARY_PATH, &file_canary).await?;
    containers.push(container(&app, "app", &tag));

    // Report what Docker says it did, not what we asked for.
    let inspected = docker::inspect(&docker, &app).await?;
    let network_info = docker
        .inspect_network(
            &network,
            None::<bollard::query_parameters::InspectNetworkOptions>,
        )
        .await
        .context("inspect the sandbox network")?;
    let host = inspected.host_config.unwrap_or_default();
    info.state = SandboxState::Ready;
    info.network = network.clone();
    info.internet_access = network_info.internal != Some(true);
    info.user = inspected.config.and_then(|c| c.user).unwrap_or_default();
    info.memory_limit_bytes = host.memory.unwrap_or_default().max(0) as u64;
    info.cpu_limit = host.nano_cpus.unwrap_or_default() as f64 / 1e9;
    info.pids_limit = host.pids_limit.unwrap_or_default().max(0) as u32;
    info.read_only_root = host.readonly_rootfs == Some(true);
    info.containers = containers;
    ensure!(
        !info.internet_access,
        "Docker reports the sandbox network as not internal; refusing to use it"
    );
    publish(id, sink, info);

    Ok(Sandbox {
        id: id.to_owned(),
        guard: guard.clone(),
        app: Arc::new(App {
            docker,
            name: app,
            sandbox: id.to_owned(),
            guard: guard.clone(),
            sink: sink.clone(),
            gateway,
            watch,
            port,
            file_canary: file_canary.clone(),
            born,
            lifetime: limits.lifetime,
            // It started once, so a restart that takes much longer is stuck.
            startup: (born.elapsed() * 2)
                .clamp(RESTART_AT_LEAST.min(limits.startup), limits.startup),
            unanswered: AtomicBool::new(false),
            incomplete: AtomicBool::new(false),
            restarts: tokio::sync::Mutex::new(0),
        }),
        canaries: vec![
            Canary {
                kind: CanaryKind::Env,
                location: env_canary_name.to_owned(),
                value: env_canary,
            },
            Canary {
                kind: CanaryKind::File,
                location: FILE_CANARY_PATH.to_owned(),
                value: file_canary,
            },
        ],
    })
}

/// Everything in the sandbox that differs from the project, for `SandboxInfo::mocked`: a
/// result must not be read as if the real thing had been there.
fn not_the_real_thing(context: &image::Context_, values: Option<&str>) -> Vec<String> {
    let stand_ins = pc_analyzer::STAND_INS
        .iter()
        .filter(|(name, _)| context.stand_ins.contains(name))
        .map(|(name, why)| format!("{name}: {why}"));
    let placeholders = context.placeholders.iter();
    let placeholders =
        placeholders.map(|path| format!("{path}: {}", pc_analyzer::placeholder(path).1));
    let missing = context
        .missing
        .iter()
        .map(|(name, why)| format!("{name}: NOT INSTALLED in the sandbox: {why}"));
    stand_ins
        .chain(placeholders)
        .chain(missing)
        .chain(context.notes.iter().cloned())
        .chain(values.map(str::to_owned))
        .collect()
}

/// The names of the variables the app reads that neither the user nor a service of the
/// sandbox gives a value, so one was made up. `NODE_ENV=development` is a choice, not a
/// stand-in for anything.
fn made_up(spec: &SandboxSpec) -> Option<String> {
    const SHOWN: usize = 20;
    let given = |name: &str| {
        let services = &spec.plan.services;
        matches!(name, "PORT" | "NODE_ENV")
            || spec.config.env.contains_key(name)
            || services.iter().any(|s| s.env == name)
    };
    let names: Vec<&str> = spec
        .plan
        .env
        .keys()
        .map(String::as_str)
        .filter(|name| !given(name))
        .collect();
    let more = match names.len().saturating_sub(SHOWN) {
        0 => String::new(),
        more => format!(" and {more} more"),
    };
    (!names.is_empty()).then(|| format!("{}{more}", names[..names.len().min(SHOWN)].join(", ")))
}

/// What to do about files the app did not find when it started.
fn about_missing(files: &[String]) -> String {
    const SHOWN: usize = 8;
    let more = match files.len().saturating_sub(SHOWN) {
        0 => String::new(),
        more => format!(" and {more} more"),
    };
    format!(
        "The app looks for files that are not in the sandbox: {}{more}. Built files are often \
         missing from a source folder. Name them under \"placeholders\" in proofcell.json, with \
         the path from the project's folder: one the project has is copied, any other is \
         created without content, which is enough if the app only checks that it is there.",
        files[..files.len().min(SHOWN)].join(", ")
    )
}

fn container(name: &str, role: &str, image: &str) -> SandboxContainer {
    SandboxContainer {
        name: name.to_owned(),
        role: role.to_owned(),
        image: image.to_owned(),
    }
}

/// How long a start takes before it is worth saying that it is being waited for.
const SLOW_START: Duration = Duration::from_secs(20);
/// A restart is given at least this long, however quick the first start was.
const RESTART_AT_LEAST: Duration = Duration::from_secs(30);

/// Waits until `host:port` accepts connections inside the sandbox, or says why not. A
/// process that is still running is given until `limit`: that it is slow and that it is
/// stuck look the same until it is done.
async fn wait_for(
    docker: &Docker,
    gateway: &Gateway,
    container: &str,
    (host, port): (&str, u16),
    limit: Duration,
    (guard, sink): (&Guard, &dyn EventSink),
) -> Result<()> {
    let started = Instant::now();
    let mut said_slow = false;
    loop {
        if gateway.probe(host, port).await {
            return Ok(());
        }
        if guard.is_killed() {
            return Err(GuardError::Killed.into());
        }
        if let Some(code) = docker::exit_code(docker, container).await {
            bail!(
                "{host} stopped while starting (exit code {code}):\n{}",
                docker::last_log_lines(docker, container, 25).await
            );
        }
        if started.elapsed() > limit {
            let doing = doing(docker, container).await;
            bail!(
                "{host} was still running after {} s and had not opened port {port}. {}\n{}",
                limit.as_secs(),
                doing.explain(port),
                docker::last_log_lines(docker, container, 25).await
            );
        }
        if !said_slow && started.elapsed() > SLOW_START && limit > SLOW_START {
            said_slow = true;
            sink.log(
                "system",
                &format!(
                    "{host} is still running but has not opened port {port}; waiting up to {} s",
                    limit.as_secs()
                ),
            );
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// What a process that did not open its port was doing instead.
#[derive(Debug, Default, PartialEq)]
struct Doing {
    /// Ports it listens on.
    ports: Vec<u16>,
    /// Processor time it used in one second, if that could be read.
    busy: Option<Duration>,
}

impl Doing {
    /// Reads two lines of `cpu.stat`, a second apart, then `/proc/net/tcp` and `tcp6`.
    fn read(output: &str) -> Self {
        let mut used = output
            .lines()
            .filter_map(|l| l.strip_prefix("usage_usec ")?.trim().parse::<u64>().ok());
        let busy = used
            .next()
            .zip(used.next())
            .map(|(before, after)| Duration::from_micros(after.saturating_sub(before)));
        let mut ports: Vec<u16> = output
            .lines()
            .filter_map(|line| {
                let mut fields = line.split_whitespace().skip(1);
                let (address, port) = fields.next()?.split_once(':')?;
                let listening = fields.nth(1) == Some("0A");
                // Docker's own name server, which every container has.
                (listening && address != "0B00007F")
                    .then(|| u16::from_str_radix(port, 16).ok())
                    .flatten()
            })
            .collect();
        ports.sort_unstable();
        ports.dedup();
        ports.truncate(8);
        Self { ports, busy }
    }

    fn explain(&self, wanted: u16) -> String {
        let others: Vec<String> = self
            .ports
            .iter()
            .filter(|&&p| p != wanted)
            .map(u16::to_string)
            .collect();
        if let Some(first) = self.ports.iter().find(|&&p| p != wanted) {
            format!(
                "It listens on port {} instead: if that is the app, set \"port\": {first} in \
                 proofcell.json.",
                others.join(", ")
            )
        } else if self.busy.is_some_and(|b| b > Duration::from_millis(200)) {
            "It was still working, so it may only be slow to start. Its last lines:".to_owned()
        } else if self.busy.is_some() {
            "It was doing nothing, waiting for something: a timer, a service that is not \
             there, or a connection out, which the sandbox does not have. Its last lines:"
                .to_owned()
        } else {
            "Its last lines:".to_owned()
        }
    }
}

async fn doing(docker: &Docker, container: &str) -> Doing {
    let stat = "grep usage_usec /sys/fs/cgroup/cpu.stat";
    let script = format!("{stat}; sleep 1; {stat}; cat /proc/net/tcp /proc/net/tcp6");
    let command = ["/bin/sh", "-c", &script];
    let output = docker::output(docker, container, &command);
    let output = tokio::time::timeout(Duration::from_secs(10), output).await;
    Doing::read(&output.ok().and_then(Result::ok).unwrap_or_default())
}

/// Removes every container and network labelled with this id, however far `start` got.
/// Never gated by the guard.
pub async fn destroy(id: &str) -> Result<()> {
    // Nothing can have been created under an id that `start` refuses.
    if !valid_id(id) {
        return Ok(());
    }
    // Before the removal: a tool run of this id must not take it for its own end.
    tool::destroyed(id);
    let docker = docker::connect()?;
    docker::remove_labelled(&docker, docker::SANDBOX_LABEL, id).await?;
    let live = lock(&LIVE).remove(id);
    if let Some((sink, mut info)) = live {
        info.state = SandboxState::Destroyed;
        emit_info(sink.as_ref(), &info);
    }
    Ok(())
}

pub async fn docker_version() -> Option<String> {
    let docker = docker::connect().ok()?;
    tokio::time::timeout(Duration::from_secs(5), docker.version())
        .await
        .ok()?
        .ok()?
        .version
}

/// Removes the images built for a project of this instance, when the project goes or its
/// files are replaced. Returns how many; fails if one is still in use.
pub async fn remove_images(instance: &str, project: &str) -> Result<usize> {
    ensure!(valid_id(instance), "invalid instance {instance:?}");
    ensure!(valid_id(project), "invalid project {project:?}");
    let docker = docker::connect()?;
    let removed = image::remove(&docker, ImageOwner { instance, project }, 0, None).await;
    // While a build runs, that one sweeps when it ends.
    if image::sweep(&docker).await == image::Swept::InUse {
        image::sweep_later(&docker);
    }
    removed
}

/// Removes every sandbox this instance left behind, for example by a crash. Built images
/// are kept as a cache.
pub async fn cleanup_orphans(instance: &str) -> Result<usize> {
    ensure!(valid_id(instance), "invalid instance {instance:?}");
    let docker = docker::connect()?;
    docker::remove_labelled(&docker, docker::INSTANCE_LABEL, instance).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_stuck_app_was_doing_is_read_from_the_container() {
        let tcp = "  sl  local_address rem_address   st
   0: 0B00007F:8A2F 00000000:0000 0A 00000000:00000000
   1: 00000000:20FB 00000000:0000 0A 00000000:00000000
   2: 0100007F:0BB8 0100007F:D2F0 01 00000000:00000000
   0: 00000000000000000000000000000000:20FB 00000000000000000000000000000000:0000 0A";
        let idle = Doing::read(&format!("usage_usec 1000\nusage_usec 1500\n{tcp}"));
        // Not the name server, not the connection, and the same port once.
        assert_eq!(idle.ports, [8443]);
        assert!(
            idle.explain(3000)
                .starts_with("It listens on port 8443 instead")
        );
        assert!(idle.explain(3000).contains("\"port\": 8443"));
        assert!(idle.explain(8443).starts_with("It was doing nothing"));
        let working = Doing::read("usage_usec 1000\nusage_usec 901000\n");
        assert!(working.explain(3000).starts_with("It was still working"));
        // Nothing could be read: nothing is claimed.
        assert_eq!(Doing::read("").explain(3000), "Its last lines:");
    }

    #[test]
    fn ids_that_could_escape_names_or_filters_are_refused() {
        assert!(valid_id("5f0c9a1e-7b3d-4c2a-9f41-0d6e8b2c1a90"));
        for bad in ["", "-x", "a b", "a/b", "a=b", "../x", &"x".repeat(65)] {
            assert!(!valid_id(bad), "{bad:?}");
        }
    }
}

#[cfg(test)]
mod mocked_tests {
    use super::*;

    #[test]
    fn a_package_that_is_not_installed_is_said_to_be_missing() {
        let image = || image::Image {
            tar: Vec::new(),
            tag: String::new(),
        };
        let context = image::Context_ {
            app: image(),
            deps: None,
            typescript: false,
            stand_ins: Vec::new(),
            scripted: Vec::new(),
            placeholders: Vec::new(),
            optional: Vec::new(),
            missing: vec![("docopt".to_owned(), python::NO_WHEEL.to_owned())],
            locked: Default::default(),
            notes: vec!["package versions: not those of uv.lock".into()],
        };
        let said = not_the_real_thing(&context, None);
        assert_eq!(said.len(), 2, "{said:?}");
        assert_eq!(said[1], context.notes[0]);
        assert!(
            said[0].starts_with("docopt: NOT INSTALLED in the sandbox: pypi.org has no wheel"),
            "{said:?}"
        );
    }
}
