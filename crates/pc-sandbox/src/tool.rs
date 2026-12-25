//! A program run over files, not over a network: Semgrep over a project's source.
//!
//! The container has no network at all and nothing mounted from the host. It is as locked
//! down as an app container, gets the files as an archive on its stdin, and is removed
//! however the run ends.

use crate::docker::{self, ContainerSpec, Owner};
use crate::gateway::lock;
use crate::{Limits, image, valid_id};
use anyhow::{Context, Result, anyhow, bail, ensure};
use bollard::Docker;
use bollard::container::{AttachContainerResults, LogOutput};
use bollard::errors::Error as DockerError;
use bollard::models::ImageInspect;
use bollard::query_parameters::{
    AttachContainerOptionsBuilder, InspectImageOptions, WaitContainerOptions,
};
use futures_util::{Stream, StreamExt};
use pc_core::{EventSink, Guard, GuardError};
use std::collections::{BTreeMap, HashMap};
use std::pin::Pin;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncWrite, AsyncWriteExt};
use tokio::sync::oneshot;

/// What a program's output is cut at. Its own report is what is wanted, not all it can say.
const MAX_STDOUT: usize = 16 * 1024 * 1024;
/// The end of the error output is kept: that is where a program says why it failed.
const MAX_STDERR: usize = 64 * 1024;
/// No account of the image is used, so that no image has to have one.
const USER: &str = "65534:65534";
const WORK: &str = "/work";
const MAX_TIMEOUT: Duration = Duration::from_secs(60 * 60);
/// How much later than `ToolSpec::timeout` the container stops by itself, for the case that
/// this process is gone.
const BACKSTOP: u64 = 5;
/// Docker's own minimum is lower, and `0` would mean no limit.
const MIN_MEMORY: u64 = 16 * 1024 * 1024;
const MAX_MEMORY: u64 = 4 * 1024 * 1024 * 1024;
const FILES_IN: &[u8] = b"proofcell: files are in\n";
/// Takes the archive of `$1` bytes from stdin, then runs what follows. Counted, because a
/// named pipe cannot signal the end of the input.
const UNPACK: &str = r#"head -c "$1" | tar -x -f - -C /work || exit 125
shift
echo "proofcell: files are in" >&2
cd /work || exit 125
"$@" </dev/null
exit $?"#;
/// Everything under one time limit. `timeout` must not be the container's first process:
/// BusyBox's cannot kill that one, and the container would run for ever.
const LIMITED: &str = r#"limit=$1
script=$2
shift 2
timeout -s KILL "$limit" sh -c "$script" sh "$@"
exit $?"#;

/// The runs going on, and whether `destroy` was called for each.
static RUNNING: LazyLock<Mutex<HashMap<String, bool>>> = LazyLock::new(Mutex::default);

/// Told by `destroy`, before it removes anything: a run that is taken away did not end.
pub(crate) fn destroyed(id: &str) {
    if let Some(removed) = lock(&RUNNING).get_mut(id) {
        *removed = true;
    }
}

/// One run of a program over files.
pub struct ToolSpec {
    /// Like a sandbox id: `destroy(id)` removes it too.
    pub id: String,
    pub instance: String,
    /// Must be there already; never pulled here. It needs `sh`, `head`, `tar` and `timeout`.
    pub image: String,
    pub command: Vec<String>,
    /// Relative paths, put under `/work`, which is the working folder.
    pub files: Vec<(String, Vec<u8>)>,
    pub env: BTreeMap<String, String>,
    pub memory_bytes: u64,
    pub timeout: Duration,
}

#[derive(Debug)]
pub struct ToolOutput {
    /// Cut at 16 MiB, which `truncated` says.
    pub stdout: Vec<u8>,
    /// The end of the error output.
    pub stderr: String,
    /// `None` if the program was stopped for taking too long.
    pub exit_code: Option<i64>,
    pub timed_out: bool,
    pub truncated: bool,
}

/// Runs `spec.command` over `spec.files`, with no network and nothing of the host. The
/// container is removed however this ends, also if the future is dropped.
pub async fn run_tool(
    spec: ToolSpec,
    guard: Guard,
    sink: Arc<dyn EventSink>,
) -> Result<ToolOutput> {
    check(&spec)?;
    let archive = pack(&spec.files)?;
    // A task of its own, so that a caller that gives up cannot stop the removal halfway.
    // `waiting` is dropped with this future, which the task notices.
    let (waiting, given_up) = oneshot::channel::<()>();
    let task = tokio::spawn(contained(spec, archive, guard, sink, given_up));
    let result = task.await;
    drop(waiting);
    result.context("the tool run was lost")?
}

fn check(spec: &ToolSpec) -> Result<()> {
    ensure!(valid_id(&spec.id), "invalid tool run id {:?}", spec.id);
    ensure!(
        valid_id(&spec.instance),
        "invalid instance {:?}",
        spec.instance
    );
    ensure!(!spec.image.is_empty(), "no image to run");
    ensure!(!spec.command.is_empty(), "no program to run");
    ensure!(
        (MIN_MEMORY..=MAX_MEMORY).contains(&spec.memory_bytes),
        "a tool run needs between {MIN_MEMORY} and {MAX_MEMORY} bytes of memory"
    );
    ensure!(
        !spec.timeout.is_zero() && spec.timeout <= MAX_TIMEOUT,
        "a tool run needs a time limit of at most an hour"
    );
    for (name, value) in &spec.env {
        ensure!(
            !name.is_empty() && !name.contains(['=', '\0']) && !value.contains('\0'),
            "invalid environment variable {name:?}"
        );
    }
    Ok(())
}

/// The files as one archive. A file the analyzer calls a secret is refused, as it is for an
/// app. A YAML file is not refused for its name alone, because a rules file may be called
/// `secrets.yaml`.
fn pack(files: &[(String, Vec<u8>)]) -> Result<Vec<u8>> {
    let size: usize = files.iter().map(|(_, data)| data.len()).sum();
    ensure!(
        size <= image::MAX_CONTEXT_BYTES,
        "the files for this run are {size} bytes, over the {} limit",
        image::MAX_CONTEXT_BYTES
    );
    let mut tar = tar::Builder::new(Vec::new());
    for (path, data) in files {
        image::plain(path)?;
        let judged = match path.rsplit_once('.') {
            Some((stem, "yaml" | "yml")) => format!("{stem}.rule"),
            _ => path.clone(),
        };
        ensure!(
            !pc_analyzer::is_secret(&judged),
            "refusing to copy {path:?}: it looks like a secret"
        );
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Regular);
        header.set_size(data.len() as u64);
        header.set_mode(0o644);
        header.set_mtime(0);
        tar.append_data(&mut header, path, data.as_slice())
            .with_context(|| format!("pack {path}"))?;
    }
    Ok(tar.into_inner()?)
}

/// Creates the container, runs it and removes it.
async fn contained(
    spec: ToolSpec,
    archive: Vec<u8>,
    guard: Guard,
    sink: Arc<dyn EventSink>,
    mut given_up: oneshot::Receiver<()>,
) -> Result<ToolOutput> {
    let id = spec.id.clone();
    let docker = docker::connect()?;
    guard.open(&id)?;
    lock(&RUNNING).insert(id.clone(), false);
    let result = async {
        guard.check(&id, "tool.run")?;
        // Not interrupted: a create request that is abandoned can complete after the removal.
        let name = create(&docker, &spec, archive.len()).await?;
        // The kill switch may have been engaged in the meantime.
        guard.check(&id, "tool.start")?;
        sink.log(
            "system",
            &format!(
                "running {} over {} files, with no network",
                spec.image,
                spec.files.len()
            ),
        );
        tokio::select! {
            output = drive(&docker, &name, &archive, spec.timeout, spec.memory_bytes) => output,
            _ = &mut given_up => Err(anyhow!("the tool run was cancelled")),
            () = killed(&guard) => Err(GuardError::Killed.into()),
        }
    }
    .await;
    // A program killed by the removal or the kill switch has an exit code, which must not be
    // taken for the end of a run.
    let result = if lock(&RUNNING).remove(&id) == Some(true) {
        Err(anyhow!("the tool run was removed while it was running"))
    } else if guard.is_killed() {
        Err(GuardError::Killed.into())
    } else {
        result
    };
    if let Err(error) = docker::remove_labelled(&docker, docker::SANDBOX_LABEL, &id).await {
        sink.log(
            "system",
            &format!("the container of a tool run could not be removed: {error:#}"),
        );
    }
    guard.close(&id);
    result
}

async fn killed(guard: &Guard) {
    while !guard.is_killed() {
        tokio::time::sleep(image::KILL_POLL).await;
    }
}

async fn create(docker: &Docker, spec: &ToolSpec, archive: usize) -> Result<String> {
    let Some(found) = find(docker, &spec.image).await? else {
        bail!(
            "the image {} is not there; it has to be downloaded first",
            spec.image
        );
    };
    // Docker would mount a volume of its own wherever the image declares one.
    let volumes = found.config.and_then(|c| c.volumes).unwrap_or_default();
    let limits = Limits::default();
    let name = format!("proofcell-{}-tool", spec.id);
    // The inner `sh` of the time limit gets `$1` = the archive's size.
    let lifetime = spec.timeout.as_millis().div_ceil(1000) as u64 + BACKSTOP;
    let mut env = BTreeMap::from([("HOME".to_owned(), "/tmp".to_owned())]);
    env.extend(spec.env.clone());
    let entrypoint = ["sh", "-c", LIMITED, "sh"]
        .map(str::to_owned)
        .into_iter()
        .chain([lifetime.to_string(), UNPACK.to_owned(), archive.to_string()])
        .collect();
    // Room for the files and for what the program writes next to them. All of it is memory,
    // and counts against the limit.
    let room = archive.div_ceil(1024 * 1024) + 64;
    let owner = Owner {
        sandbox: &spec.id,
        instance: &spec.instance,
    };
    let mut tmpfs = vec![
        ("/tmp".to_owned(), "rw,noexec,nosuid,size=64m".to_owned()),
        (
            WORK.to_owned(),
            format!("rw,noexec,nosuid,size={room}m,mode=0700,uid=65534,gid=65534"),
        ),
    ];
    for path in volumes {
        let path = path.trim_end_matches('/');
        if path.starts_with('/') && !tmpfs.iter().any(|(taken, _)| taken == path) {
            let options = "rw,noexec,nosuid,size=16m".to_owned();
            tmpfs.push((path.to_owned(), options));
        }
    }
    docker::create(
        docker,
        owner,
        ContainerSpec {
            name: name.clone(),
            image: spec.image.clone(),
            network: docker::NO_NETWORK.to_owned(),
            entrypoint: Some(entrypoint),
            cmd: spec.command.clone(),
            env: env.iter().map(|(k, v)| format!("{k}={v}")).collect(),
            user: Some(USER.to_owned()),
            working_dir: Some(WORK.to_owned()),
            memory: spec.memory_bytes as i64,
            cpus: limits.cpus,
            pids: i64::from(limits.pids),
            read_only: true,
            tmpfs,
            stdin: true,
            // Its output is the report; it does not belong on disk.
            keep_logs: false,
            ..Default::default()
        },
    )
    .await?;
    Ok(name)
}

type Output = Pin<Box<dyn Stream<Item = Result<LogOutput, DockerError>> + Send>>;
type Input = Pin<Box<dyn AsyncWrite + Send>>;

/// What the program has said so far.
#[derive(Default)]
struct Said {
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    truncated: bool,
    files_in: bool,
}

impl Said {
    fn out(&mut self, bytes: &[u8]) {
        let room = MAX_STDOUT - self.stdout.len();
        self.stdout
            .extend_from_slice(&bytes[..bytes.len().min(room)]);
        self.truncated |= bytes.len() > room;
    }

    fn err(&mut self, bytes: &[u8]) {
        self.stderr.extend_from_slice(bytes);
        // Our own line, which comes before anything of the program.
        if !self.files_in
            && let Some(at) = self
                .stderr
                .windows(FILES_IN.len())
                .position(|w| w == FILES_IN)
        {
            self.stderr.drain(at..at + FILES_IN.len());
            self.files_in = true;
        }
        if self.stderr.len() > 2 * MAX_STDERR {
            self.stderr.drain(..self.stderr.len() - MAX_STDERR);
        }
    }

    fn error_output(&self) -> String {
        let from = self.stderr.len().saturating_sub(MAX_STDERR);
        String::from_utf8_lossy(&self.stderr[from..]).into_owned()
    }
}

/// Sends the files to the started container and reads what it says, until it stops or the
/// time is up.
async fn drive(
    docker: &Docker,
    name: &str,
    archive: &[u8],
    timeout: Duration,
    memory: u64,
) -> Result<ToolOutput> {
    let options = AttachContainerOptionsBuilder::default()
        .stream(true)
        .stdin(true)
        .stdout(true)
        .stderr(true)
        .build();
    let AttachContainerResults { output, input } = docker
        .attach_container(name, Some(options))
        .await
        .context("attach to the tool's container")?;
    let mut input: Input = input;
    let mut output: Output = output;
    docker::start(docker, name).await?;
    let started = Instant::now();
    let mut said = Said::default();
    let run = async {
        let send = async {
            // A container that stopped takes no more input; what it said explains it.
            let _ = input.write_all(archive).await;
            let _ = input.flush().await;
        };
        let receive = async {
            while let Some(Ok(chunk)) = output.next().await {
                match chunk {
                    LogOutput::StdErr { message } => said.err(&message),
                    LogOutput::StdOut { message } => said.out(&message),
                    _ => {}
                }
            }
        };
        tokio::join!(send, receive);
        let mut wait = docker.wait_container(name, None::<WaitContainerOptions>);
        match wait.next().await {
            Some(Ok(response)) => Ok(response.status_code),
            // bollard reports a non-zero exit code as an error that carries it.
            Some(Err(DockerError::DockerContainerWaitError { code, .. })) => Ok(code),
            Some(Err(error)) => Err(anyhow!(error).context("wait for the tool")),
            None => bail!("Docker did not say how the tool ended"),
        }
    };
    let waited = tokio::time::timeout(timeout, run).await;
    let mut stderr = said.error_output();
    let (exit_code, timed_out) = match waited {
        Err(_) => (None, true),
        Ok(code) => {
            let code = code?;
            let state = docker::inspect(docker, name).await?.state;
            let out_of_memory = state.and_then(|s| s.oom_killed) == Some(true);
            if out_of_memory {
                stderr.push_str(&format!(
                    "\nthe program was stopped for using more than {} MB of memory",
                    memory / 1024 / 1024
                ));
            }
            // Its own time limit, if that one came first.
            let too_long = code == 137 && !out_of_memory && started.elapsed() >= timeout;
            ensure!(
                said.files_in || too_long,
                "the files could not be put into the tool's container: {stderr}"
            );
            ((!too_long).then_some(code), too_long)
        }
    };
    Ok(ToolOutput {
        stdout: said.stdout,
        stderr,
        exit_code,
        timed_out,
        truncated: said.truncated,
    })
}

/// What Docker says about an image, if it has it.
async fn find(docker: &Docker, image: &str) -> Result<Option<ImageInspect>> {
    let (name, tag) = docker::split_reference(image);
    let reference = docker::reference(name, tag);
    match docker
        .inspect_image(&reference, None::<InspectImageOptions>)
        .await
    {
        Ok(found) => Ok(Some(found)),
        Err(DockerError::DockerResponseServerError {
            status_code: 404, ..
        }) => Ok(None),
        Err(error) => Err(error).with_context(|| format!("inspect image {image}")),
    }
}

/// Whether Docker has this image.
pub async fn has_image(image: &str) -> Result<bool> {
    Ok(find(&docker::connect()?, image).await?.is_some())
}

/// Downloads an image that is not there. Stops when the kill switch is engaged.
pub async fn pull_image(image: &str, guard: Guard) -> Result<()> {
    let docker = docker::connect()?;
    if find(&docker, image).await?.is_some() {
        return Ok(());
    }
    guard.check_network("image.pull", image)?;
    tokio::select! {
        pulled = docker::pull(&docker, image) => pulled,
        () = killed(&guard) => Err(GuardError::Killed.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packed(path: &str) -> Result<Vec<u8>> {
        pack(&[(path.to_owned(), b"x".to_vec())])
    }

    #[test]
    fn only_plain_paths_and_no_secrets_are_packed() {
        for good in ["a.py", "app/routes/a.py", "rules/secrets.yaml", "a b.py"] {
            assert!(packed(good).is_ok(), "{good}");
        }
        for bad in [
            "",
            "/etc/passwd",
            "../a.py",
            "a/../../b.py",
            ".env",
            "conf/.env.local",
            ".env.yaml",
            "certs/server.key",
            "secrets.json",
            ".ssh/config.yaml",
        ] {
            assert!(packed(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn output_is_cut_and_said_to_be() {
        let mut said = Said::default();
        said.out(&vec![b'a'; MAX_STDOUT - 1]);
        assert!(!said.truncated);
        said.out(b"bc");
        assert!(said.truncated);
        assert_eq!(said.stdout.len(), MAX_STDOUT);
        assert_eq!(said.stdout.last(), Some(&b'b'));
    }

    #[test]
    fn the_end_of_the_error_output_is_kept_without_our_line() {
        let mut said = Said::default();
        said.err(b"proofcell: fil");
        said.err(b"es are in\nfirst\n");
        assert!(said.files_in);
        assert_eq!(said.error_output(), "first\n");
        for _ in 0..5 {
            said.err(&vec![b'x'; MAX_STDERR]);
        }
        said.err(b"last");
        let kept = said.error_output();
        assert_eq!(kept.len(), MAX_STDERR);
        assert!(kept.ends_with("xlast"));
    }
}
