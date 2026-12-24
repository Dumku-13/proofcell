//! Follows the running app: its output, its resource use, and whether it dies.

use crate::gateway::lock;
use crate::image::missing_files;
use bollard::Docker;
use bollard::query_parameters::{LogsOptionsBuilder, StatsOptionsBuilder, WaitContainerOptions};
use futures_util::StreamExt;
use pc_core::{EventKind, EventSink, SandboxMetrics};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::task::JoinHandle;

const MAX_BUFFERED_LINES: usize = 5_000;
const MAX_LINE_BYTES: usize = 4 * 1024;
/// A chatty app must not flood the event stream.
const MAX_LOG_EVENTS: usize = 2_000;
/// Files named that the app did not find. A request may ask for any number of them.
const MAX_MISSING: usize = 10;
const METRICS_EVERY: Duration = Duration::from_millis(1_900);

#[derive(Default)]
struct Lines {
    buffer: VecDeque<String>,
    reported: usize,
    partial: Vec<u8>,
    /// Docker's time stamp of the newest entry read.
    newest: String,
    /// Entries up to this one were read before the app was restarted.
    skip_to: String,
    /// Files the app did not find, each said once.
    missing: Vec<String>,
}

impl Lines {
    /// One log entry as Docker sends it with time stamps: `<time> <text>`.
    fn entry(&mut self, bytes: &[u8], sink: &dyn EventSink) {
        let Some(space) = bytes.iter().position(|b| *b == b' ') else {
            return self.feed(bytes, sink);
        };
        // Fixed width, so comparing the text compares the times.
        let time = String::from_utf8_lossy(&bytes[..space]);
        if *time <= *self.skip_to {
            return;
        }
        if *time > *self.newest {
            self.newest = time.into_owned();
        }
        self.feed(&bytes[space + 1..], sink);
    }

    fn feed(&mut self, bytes: &[u8], sink: &dyn EventSink) {
        for piece in bytes.split_inclusive(|b| *b == b'\n') {
            let room = MAX_LINE_BYTES.saturating_sub(self.partial.len());
            self.partial
                .extend_from_slice(&piece[..piece.len().min(room)]);
            if piece.ends_with(b"\n") {
                self.finish(sink);
            }
        }
    }

    fn finish(&mut self, sink: &dyn EventSink) {
        let line = String::from_utf8_lossy(&self.partial).trim_end().to_owned();
        self.partial.clear();
        if self.reported < MAX_LOG_EVENTS {
            sink.log("app", &line);
        } else if self.reported == MAX_LOG_EVENTS {
            sink.log("system", "further app output is not shown");
        }
        self.reported += 1;
        for file in missing_files(&line) {
            if self.missing.len() == MAX_MISSING || self.missing.contains(&file) {
                continue;
            }
            let about = format!(
                "the app looked for {file}, which is not in the sandbox. If the project makes it \
                 when it is built, build it first, or name it under \"placeholders\" in \
                 proofcell.json to have a stand-in made"
            );
            sink.log("system", &about);
            self.missing.push(file);
        }
        if self.buffer.len() == MAX_BUFFERED_LINES {
            self.buffer.pop_front();
        }
        self.buffer.push_back(line);
    }
}

pub(crate) struct Watch {
    docker: Docker,
    container: String,
    sink: Arc<dyn EventSink>,
    lines: Arc<Mutex<Lines>>,
    /// The log reader first.
    tasks: Mutex<Vec<JoinHandle<()>>>,
}

impl Drop for Watch {
    fn drop(&mut self) {
        for task in lock(&self.tasks).iter() {
            task.abort();
        }
    }
}

impl Watch {
    pub fn start(docker: Docker, container: String, sink: Arc<dyn EventSink>) -> Self {
        let watch = Self {
            docker,
            container,
            sink,
            lines: Arc::default(),
            tasks: Mutex::default(),
        };
        *lock(&watch.tasks) = watch.spawn();
        watch
    }

    fn spawn(&self) -> Vec<JoinHandle<()>> {
        let (docker, container, sink) = (&self.docker, &self.container, &self.sink);
        vec![
            tokio::spawn(follow_logs(
                docker.clone(),
                container.clone(),
                sink.clone(),
                self.lines.clone(),
            )),
            tokio::spawn(report_metrics(
                docker.clone(),
                container.clone(),
                sink.clone(),
            )),
            tokio::spawn(report_exit(docker.clone(), container.clone(), sink.clone())),
        ]
    }

    /// Takes up the container again after a restart, without repeating old output.
    pub async fn follow_again(&self) {
        let mut old = std::mem::take(&mut *lock(&self.tasks)).into_iter();
        // The log reader ends by itself once it has read the last run.
        if let Some(mut logs) = old.next()
            && tokio::time::timeout(Duration::from_secs(2), &mut logs)
                .await
                .is_err()
        {
            logs.abort();
        }
        old.for_each(|task| task.abort());
        {
            let mut lines = lock(&self.lines);
            lines.skip_to = lines.newest.clone();
        }
        *lock(&self.tasks) = self.spawn();
    }

    /// Lines written since the previous call.
    pub fn drain(&self) -> Vec<String> {
        lock(&self.lines).buffer.drain(..).collect()
    }
}

async fn follow_logs(
    docker: Docker,
    container: String,
    sink: Arc<dyn EventSink>,
    lines: Arc<Mutex<Lines>>,
) {
    let options = LogsOptionsBuilder::default()
        .follow(true)
        .stdout(true)
        .stderr(true)
        .timestamps(true)
        .build();
    let mut stream = docker.logs(&container, Some(options));
    while let Some(Ok(chunk)) = stream.next().await {
        lock(&lines).entry(&chunk.into_bytes(), sink.as_ref());
    }
    let mut lines = lock(&lines);
    if !lines.partial.is_empty() {
        lines.finish(sink.as_ref());
    }
}

async fn report_metrics(docker: Docker, container: String, sink: Arc<dyn EventSink>) {
    let options = StatsOptionsBuilder::default().stream(true).build();
    let mut stream = docker.stats(&container, Some(options));
    let mut last: Option<Instant> = None;
    while let Some(Ok(stats)) = stream.next().await {
        if last.is_some_and(|t| t.elapsed() < METRICS_EVERY) {
            continue;
        }
        let pids = stats
            .pids_stats
            .as_ref()
            .and_then(|p| p.current)
            .unwrap_or_default();
        // A stopped container reports zeros for ever.
        if pids == 0 {
            continue;
        }
        let total = |c: &Option<bollard::models::ContainerCpuStats>| {
            c.as_ref()
                .and_then(|c| Some((c.cpu_usage.as_ref()?.total_usage?, c.system_cpu_usage?)))
        };
        let cpu_percent = match (total(&stats.cpu_stats), total(&stats.precpu_stats)) {
            (Some((cpu, system)), Some((cpu_before, system_before))) if system > system_before => {
                let cores = stats
                    .cpu_stats
                    .as_ref()
                    .and_then(|c| c.online_cpus)
                    .unwrap_or(1);
                cpu.saturating_sub(cpu_before) as f64 / (system - system_before) as f64
                    * f64::from(cores)
                    * 100.0
            }
            _ => 0.0,
        };
        let memory = stats.memory_stats.as_ref();
        let cache = memory
            .and_then(|m| m.stats.as_ref())
            .and_then(|s| s.get("inactive_file").copied())
            .unwrap_or_default();
        let metrics = SandboxMetrics {
            cpu_percent: (cpu_percent * 10.0).round() / 10.0,
            memory_bytes: memory
                .and_then(|m| m.usage)
                .unwrap_or_default()
                .saturating_sub(cache),
            pids: pids as u32,
        };
        if let Ok(data) = serde_json::to_value(metrics) {
            sink.emit(EventKind::Metrics, data);
            last = Some(Instant::now());
        }
    }
}

async fn report_exit(docker: Docker, container: String, sink: Arc<dyn EventSink>) {
    let mut wait = docker.wait_container(&container, None::<WaitContainerOptions>);
    // bollard reports a non-zero exit code as an error that carries it.
    let code = match wait.next().await {
        Some(Ok(response)) => response.status_code,
        Some(Err(bollard::errors::Error::DockerContainerWaitError { code, .. })) => code,
        _ => return,
    };
    sink.log("system", &format!("the app stopped with exit code {code}"));
}

#[cfg(test)]
mod tests {
    use super::*;
    use pc_core::MemorySink;

    #[test]
    fn splits_chunks_into_lines_and_cuts_long_ones() {
        let sink = MemorySink::default();
        let mut lines = Lines::default();
        lines.feed(b"one\ntw", &sink);
        lines.feed(b"o\n", &sink);
        lines.feed(&vec![b'x'; 3 * MAX_LINE_BYTES], &sink);
        lines.feed(b"\n", &sink);
        assert_eq!(lines.buffer[0], "one");
        assert_eq!(lines.buffer[1], "two");
        assert_eq!(lines.buffer[2].len(), MAX_LINE_BYTES);
        assert_eq!(sink.events().len(), 3);
    }

    #[test]
    fn a_file_the_app_did_not_find_is_said_once() {
        let sink = MemorySink::default();
        let mut lines = Lines::default();
        let says = |file: &str| {
            format!("Error: ENOENT: no such file or directory, open '/app/{file}'\n").into_bytes()
        };
        let said = || {
            let events = sink.events();
            let about = events.iter().filter(|(_, data)| data["stream"] == "system");
            let lines = about.map(|(_, data)| data["line"].as_str().unwrap().to_owned());
            lines.collect::<Vec<_>>()
        };
        lines.feed(&says("dist/en.json"), &sink);
        lines.feed(&says("dist/en.json"), &sink);
        lines.feed(&says(".env"), &sink);
        lines.feed(b"all is well\n", &sink);
        assert_eq!(said().len(), 1);
        assert!(said()[0].contains("looked for dist/en.json, which is not in the sandbox"));
        assert!(said()[0].contains("\"placeholders\""));
        // After the app's own line.
        assert_eq!(sink.events()[0].1["stream"], "app");
        for n in 0..20 {
            lines.feed(&says(&format!("up/{n}.txt")), &sink);
        }
        assert_eq!(said().len(), MAX_MISSING);
    }
}
