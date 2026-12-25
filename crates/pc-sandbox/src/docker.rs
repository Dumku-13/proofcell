//! Docker plumbing. Everything created here carries our labels, and everything
//! removed is found by them, so other containers on the machine are never touched.

use anyhow::{Context, Result, bail, ensure};
use bollard::Docker;
use bollard::exec::{StartExecOptions, StartExecResults};
use bollard::models::{
    ContainerCreateBody, ContainerInspectResponse, EndpointSettings, ExecConfig, HostConfig,
    HostConfigLogConfig, NetworkCreateRequest, NetworkingConfig, ResourcesUlimits,
};
use bollard::query_parameters::{
    CreateContainerOptionsBuilder, CreateImageOptionsBuilder, InspectContainerOptions,
    InspectImageOptions, InspectNetworkOptions, ListContainersOptionsBuilder,
    ListNetworksOptionsBuilder, LogsOptionsBuilder, RemoveContainerOptionsBuilder,
    RestartContainerOptionsBuilder, StartContainerOptions,
};
use futures_util::StreamExt;
use pc_core::EventSink;
use std::collections::HashMap;
use std::time::Duration;
use tokio::io::AsyncWriteExt;

pub(crate) const LABEL: &str = "proofcell";
pub(crate) const SANDBOX_LABEL: &str = "proofcell.sandbox";
/// Which Proofcell created it, so that two on one machine leave each other alone.
pub(crate) const PROJECT_LABEL: &str = "proofcell.project";
pub(crate) const INSTANCE_LABEL: &str = "proofcell.instance";
/// `deps` on an image of installed packages, `app` on an image of an app.
pub(crate) const LAYER_LABEL: &str = "proofcell.layer";
/// Which installed packages an image holds, or is built on.
pub(crate) const DEPS_LABEL: &str = "proofcell.deps";
/// On every step built by a version that removes its steps itself. Only such steps are removed.
pub(crate) const SWEEP_LABEL: &str = "proofcell.sweep";
pub(crate) const NODE_IMAGE: &str = "node:24-slim";
/// Pinned: the base of FastAPI apps and of their packages.
pub(crate) const PYTHON_IMAGE: &str =
    "python:3.13-slim@sha256:8ecf205d1da0963036b80808e1d91b2a92c6eb305ecf9e663b5b4934e33d0f1f";
/// Docker's own name for no network at all.
pub(crate) const NO_NETWORK: &str = "none";

pub(crate) fn connect() -> Result<Docker> {
    Docker::connect_with_local_defaults().context("cannot reach Docker; is Docker Desktop running?")
}

#[derive(Clone, Copy)]
pub(crate) struct Owner<'a> {
    pub sandbox: &'a str,
    pub instance: &'a str,
}

fn labels(owner: Owner<'_>) -> HashMap<String, String> {
    HashMap::from([
        (LABEL.to_owned(), "1".to_owned()),
        (SANDBOX_LABEL.to_owned(), owner.sandbox.to_owned()),
        (INSTANCE_LABEL.to_owned(), owner.instance.to_owned()),
    ])
}

/// Which image a tag names now.
pub(crate) async fn image_id(docker: &Docker, image: &str) -> Result<String> {
    let found = docker
        .inspect_image(image, None::<InspectImageOptions>)
        .await;
    let found = found.with_context(|| format!("inspect image {image}"))?;
    found.id.with_context(|| format!("image {image} has no id"))
}

pub(crate) async fn ensure_image(docker: &Docker, image: &str, sink: &dyn EventSink) -> Result<()> {
    if docker
        .inspect_image(image, None::<InspectImageOptions>)
        .await
        .is_ok()
    {
        return Ok(());
    }
    sink.log("build", &format!("pulling {image} (first time only)"));
    pull(docker, image).await
}

/// The name of an image reference, and its digest if it has one, else its tag.
pub(crate) fn split_reference(image: &str) -> (&str, &str) {
    // The colon of a registry's port is followed by a path.
    let tagged = |name: &str| {
        name.rsplit_once(':')
            .filter(|(_, tag)| !tag.contains('/'))
            .map(|(name, tag)| (name.len(), tag.len()))
    };
    let (name, digest) = match image.split_once('@') {
        Some((name, digest)) => (name, Some(digest)),
        None => (image, None),
    };
    let (end, tag) = match tagged(name) {
        Some((end, length)) => (end, &name[name.len() - length..]),
        None => (name.len(), "latest"),
    };
    (&name[..end], digest.unwrap_or(tag))
}

/// The two put together again. A digest says which image, so a tag next to it is left out.
pub(crate) fn reference(name: &str, tag: &str) -> String {
    let join = if tag.contains(':') { '@' } else { ':' };
    format!("{name}{join}{tag}")
}

/// Downloads an image. Dropping the future stops it.
pub(crate) async fn pull(docker: &Docker, image: &str) -> Result<()> {
    let (name, tag) = split_reference(image);
    let options = CreateImageOptionsBuilder::default()
        .from_image(name)
        .tag(tag)
        .build();
    let mut progress = docker.create_image(Some(options), None, None);
    while let Some(step) = progress.next().await {
        let step = step.with_context(|| format!("pull {image}"))?;
        if let Some(error) = step.error_detail.and_then(|e| e.message) {
            bail!("pull {image}: {error}");
        }
    }
    Ok(())
}

/// Without this the Docker host has an address on an internal network, and whatever
/// listens there is in reach of the app.
const ISOLATED_GATEWAY: &str = "com.docker.network.bridge.gateway_mode_ipv4";

pub(crate) async fn create_network(docker: &Docker, name: &str, owner: Owner<'_>) -> Result<()> {
    docker
        .create_network(NetworkCreateRequest {
            name: name.to_owned(),
            driver: Some("bridge".to_owned()),
            // No route to the internet, the LAN or the host.
            internal: Some(true),
            enable_ipv6: Some(false),
            options: Some(HashMap::from([(
                ISOLATED_GATEWAY.to_owned(),
                "isolated".to_owned(),
            )])),
            labels: Some(labels(owner)),
            ..Default::default()
        })
        .await
        .context("create the sandbox network")?;
    // Engines before 28 take the option and ignore it.
    let created = docker
        .inspect_network(name, None::<InspectNetworkOptions>)
        .await
        .context("inspect the sandbox network")?;
    let gateway = created
        .ipam
        .and_then(|ipam| ipam.config)
        .into_iter()
        .flatten()
        .find_map(|config| config.gateway.filter(|g| !g.is_empty()));
    if let Some(gateway) = gateway {
        bail!(
            "Docker gave the sandbox network a host address ({gateway}); \
             Proofcell needs Docker Engine 28 or newer"
        );
    }
    Ok(())
}

/// What differs between the containers of a sandbox.
#[derive(Default)]
pub(crate) struct ContainerSpec {
    pub name: String,
    pub image: String,
    pub network: String,
    pub aliases: Vec<String>,
    pub entrypoint: Option<Vec<String>>,
    pub cmd: Vec<String>,
    pub env: Vec<String>,
    pub user: Option<String>,
    pub working_dir: Option<String>,
    pub memory: i64,
    pub cpus: f64,
    pub pids: i64,
    pub read_only: bool,
    pub cap_add: Vec<String>,
    pub tmpfs: Vec<(String, String)>,
    /// Keep stdin open for the host to talk to the process.
    pub stdin: bool,
    /// Whether Docker keeps the output on disk.
    pub keep_logs: bool,
}

pub(crate) async fn create(docker: &Docker, owner: Owner<'_>, spec: ContainerSpec) -> Result<()> {
    let log_config = if spec.keep_logs {
        HostConfigLogConfig {
            typ: Some("json-file".to_owned()),
            config: Some(HashMap::from([
                ("max-size".to_owned(), "5m".to_owned()),
                ("max-file".to_owned(), "1".to_owned()),
            ])),
        }
    } else {
        HostConfigLogConfig {
            typ: Some("none".to_owned()),
            config: None,
        }
    };
    let host = HostConfig {
        network_mode: Some(spec.network.clone()),
        cap_drop: Some(vec!["ALL".to_owned()]),
        cap_add: Some(spec.cap_add),
        security_opt: Some(vec!["no-new-privileges".to_owned()]),
        privileged: Some(false),
        readonly_rootfs: Some(spec.read_only),
        tmpfs: Some(spec.tmpfs.into_iter().collect()),
        memory: Some(spec.memory),
        // Equal to the memory limit: no swap on top.
        memory_swap: Some(spec.memory),
        nano_cpus: Some((spec.cpus * 1e9) as i64),
        pids_limit: Some(spec.pids),
        ulimits: Some(vec![ResourcesUlimits {
            name: Some("nofile".to_owned()),
            soft: Some(4096),
            hard: Some(4096),
        }]),
        log_config: Some(log_config),
        ..Default::default()
    };
    let endpoint = EndpointSettings {
        aliases: Some(spec.aliases),
        ..Default::default()
    };
    // There is nothing to say about a network that is none.
    let networking = (spec.network != NO_NETWORK).then(|| NetworkingConfig {
        endpoints_config: Some(HashMap::from([(spec.network, endpoint)])),
    });
    let body = ContainerCreateBody {
        image: Some(spec.image),
        entrypoint: spec.entrypoint,
        cmd: Some(spec.cmd),
        env: Some(spec.env),
        user: spec.user,
        working_dir: spec.working_dir,
        labels: Some(labels(owner)),
        open_stdin: Some(spec.stdin),
        attach_stdin: Some(spec.stdin),
        attach_stdout: Some(spec.stdin),
        attach_stderr: Some(spec.stdin),
        stdin_once: Some(spec.stdin),
        host_config: Some(host),
        networking_config: networking,
        ..Default::default()
    };
    let options = CreateContainerOptionsBuilder::default()
        .name(&spec.name)
        .build();
    docker
        .create_container(Some(options), body)
        .await
        .with_context(|| format!("create container {}", spec.name))?;
    Ok(())
}

pub(crate) async fn start(docker: &Docker, name: &str) -> Result<()> {
    docker
        .start_container(name, None::<StartContainerOptions>)
        .await
        .with_context(|| format!("start container {name}"))?;
    Ok(())
}

/// Writes a file of any size into a running container, over the process's stdin: Docker
/// copies nothing into a tmpfs or a read-only filesystem. `then` is created afterwards.
pub(crate) async fn upload(
    docker: &Docker,
    name: &str,
    path: &str,
    content: &[u8],
    then: &str,
) -> Result<()> {
    // Counted, because a named pipe cannot signal the end of the input.
    const RECEIVE: &str =
        r#"/usr/bin/head -c "$1" > "$2" && [ "$(wc -c < "$2")" -eq "$1" ] && : > "$3""#;
    let length = content.len().to_string();
    let command = ["/bin/sh", "-c", RECEIVE, "sh", &length, path, then];
    let exec = docker
        .create_exec(
            name,
            ExecConfig {
                cmd: Some(command.map(str::to_owned).to_vec()),
                attach_stdin: Some(true),
                attach_stdout: Some(true),
                attach_stderr: Some(true),
                ..Default::default()
            },
        )
        .await?;
    let StartExecResults::Attached {
        mut input,
        mut output,
    } = docker.start_exec(&exec.id, None).await?
    else {
        bail!("Docker did not attach to {name}");
    };
    input.write_all(content).await?;
    input.flush().await?;
    let mut said = String::new();
    while let Some(Ok(chunk)) = output.next().await {
        said.push_str(&String::from_utf8_lossy(&chunk.into_bytes()));
    }
    let status = docker.inspect_exec(&exec.id).await?;
    ensure!(
        status.exit_code == Some(0),
        "writing {path} in {name} failed: {said}"
    );
    Ok(())
}

/// Kills the container's process if it still runs, and starts it again.
pub(crate) async fn restart(docker: &Docker, name: &str) -> Result<()> {
    let options = RestartContainerOptionsBuilder::default().t(0).build();
    docker
        .restart_container(name, Some(options))
        .await
        .with_context(|| format!("restart container {name}"))
}

pub(crate) async fn inspect(docker: &Docker, name: &str) -> Result<ContainerInspectResponse> {
    docker
        .inspect_container(name, None::<InspectContainerOptions>)
        .await
        .with_context(|| format!("inspect container {name}"))
}

/// What a command in a running container prints, up to a bound.
pub(crate) async fn output(docker: &Docker, name: &str, command: &[&str]) -> Result<String> {
    const MOST: usize = 64 * 1024;
    let config = ExecConfig {
        cmd: Some(command.iter().map(|&part| part.to_owned()).collect()),
        attach_stdout: Some(true),
        attach_stderr: Some(true),
        ..Default::default()
    };
    let exec = docker.create_exec(name, config).await?;
    let started = docker
        .start_exec(&exec.id, None::<StartExecOptions>)
        .await?;
    let mut text = String::new();
    if let StartExecResults::Attached { mut output, .. } = started {
        while text.len() < MOST
            && let Some(Ok(chunk)) = output.next().await
        {
            text.push_str(&String::from_utf8_lossy(&chunk.into_bytes()));
        }
    }
    Ok(text)
}

/// Writes a small private file inside a running container, as the container's user.
/// The content goes through an `exec`, so it is in no environment the app can read.
pub(crate) async fn write_file(
    docker: &Docker,
    name: &str,
    path: &str,
    content: &str,
) -> Result<()> {
    let script = r#"umask 077 && printf '%s\n' "$1" > "$2""#;
    let command = ["/bin/sh", "-c", script, "sh", content, path];
    let exec = docker
        .create_exec(
            name,
            ExecConfig {
                cmd: Some(command.map(str::to_owned).to_vec()),
                attach_stdout: Some(true),
                attach_stderr: Some(true),
                ..Default::default()
            },
        )
        .await
        .with_context(|| format!("write {path} in {name}"))?;
    if let StartExecResults::Attached { mut output, .. } = docker
        .start_exec(&exec.id, None::<StartExecOptions>)
        .await
        .with_context(|| format!("write {path} in {name}"))?
    {
        while let Some(chunk) = output.next().await {
            chunk.with_context(|| format!("write {path} in {name}"))?;
        }
    }
    let code = docker.inspect_exec(&exec.id).await?.exit_code;
    ensure!(
        code == Some(0),
        "could not write {path} in {name}: {code:?}"
    );
    Ok(())
}

/// `Some(exit code)` if the container has stopped.
pub(crate) async fn exit_code(docker: &Docker, name: &str) -> Option<i64> {
    let state = inspect(docker, name).await.ok()?.state?;
    (state.running == Some(false)).then(|| state.exit_code.unwrap_or(-1))
}

pub(crate) async fn last_log_lines(docker: &Docker, name: &str, count: u32) -> String {
    let options = LogsOptionsBuilder::default()
        .stdout(true)
        .stderr(true)
        .tail(&count.to_string())
        .build();
    let mut stream = docker.logs(name, Some(options));
    let mut text = String::new();
    while let Some(Ok(chunk)) = stream.next().await {
        text.push_str(&String::from_utf8_lossy(&chunk.into_bytes()));
        if text.len() > 16 * 1024 {
            break;
        }
    }
    text.trim_end().to_owned()
}

/// Removes our containers and networks matching the label filter. Returns how many
/// were removed in total. Repeats until two passes in a row find nothing, because a
/// create request that was abandoned half way can still complete.
pub(crate) async fn remove_labelled(docker: &Docker, label: &str, value: &str) -> Result<usize> {
    let wanted = vec![format!("{LABEL}=1"), format!("{label}={value}")];
    let filters = HashMap::from([("label".to_owned(), wanted)]);

    let mut removed = 0;
    let mut empty_passes = 0;
    let mut failure = None;
    for _ in 0..12 {
        let containers = docker
            .list_containers(Some(
                ListContainersOptionsBuilder::default()
                    .all(true)
                    .filters(&filters)
                    .build(),
            ))
            .await
            .context("list our containers")?;
        let networks = docker
            .list_networks(Some(
                ListNetworksOptionsBuilder::default()
                    .filters(&filters)
                    .build(),
            ))
            .await
            .context("list our networks")?;
        if containers.is_empty() && networks.is_empty() {
            empty_passes += 1;
            if empty_passes == 2 {
                return Ok(removed);
            }
        } else {
            empty_passes = 0;
        }
        for container in containers.into_iter().filter_map(|c| c.id) {
            let options = RemoveContainerOptionsBuilder::default()
                .force(true)
                // Anonymous volumes of our own containers.
                .v(true)
                .build();
            match docker.remove_container(&container, Some(options)).await {
                Ok(()) => removed += 1,
                Err(e) => failure = Some(e.to_string()),
            }
        }
        for network in networks.into_iter().filter_map(|n| n.id) {
            match docker.remove_network(&network).await {
                Ok(()) => removed += 1,
                Err(e) => failure = Some(e.to_string()),
            }
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    bail!(
        "could not remove everything: {}",
        failure.unwrap_or_else(|| "new resources keep appearing".to_owned())
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_image_reference_is_taken_apart() {
        for (image, name, tag) in [
            ("node:24-slim", "node", "24-slim"),
            ("node", "node", "latest"),
            (
                "semgrep/semgrep:1.2.3@sha256:ab",
                "semgrep/semgrep",
                "sha256:ab",
            ),
            ("python@sha256:ab", "python", "sha256:ab"),
            ("host:5000/a/b", "host:5000/a/b", "latest"),
            ("host:5000/a/b:1", "host:5000/a/b", "1"),
        ] {
            assert_eq!(split_reference(image), (name, tag), "{image}");
        }
        assert_eq!(reference("node", "24-slim"), "node:24-slim");
        assert_eq!(reference("python", "sha256:ab"), "python@sha256:ab");
    }
}
