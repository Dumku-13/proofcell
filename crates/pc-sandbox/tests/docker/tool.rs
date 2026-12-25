//! Tool runs: a program over files, with no network at all.

use super::*;
use bollard::query_parameters::{InspectImageOptions, RemoveImageOptionsBuilder};
use pc_sandbox::{ToolOutput, ToolSpec, has_image, pull_image, run_tool};

/// Debian: GNU `timeout`, `tar` and `head`.
const DEBIAN: &str = "node:24-slim";
/// Alpine: BusyBox, as in the image Semgrep comes in.
const ALPINE: &str = "redis:7-alpine";
const MIB: u64 = 1024 * 1024;

async fn there(image: &str) {
    pull_image(image, guard()).await.unwrap();
    assert!(has_image(image).await.unwrap(), "{image}");
}

fn tool(image: &str, command: &[&str]) -> ToolSpec {
    let id = new_id();
    ToolSpec {
        instance: id.clone(),
        id,
        image: image.to_owned(),
        command: command.iter().map(|c| (*c).to_owned()).collect(),
        files: Vec::new(),
        env: BTreeMap::new(),
        memory_bytes: 256 * MIB,
        timeout: Duration::from_secs(60),
    }
}

fn sh(image: &str, script: &str) -> ToolSpec {
    tool(image, &["sh", "-c", script])
}

async fn output(spec: ToolSpec) -> ToolOutput {
    let id = spec.id.clone();
    let _cleanup = Cleanup(id.clone());
    let output = run_tool(spec, guard(), Arc::new(MemorySink::default()))
        .await
        .unwrap();
    assert_eq!(labelled(&id).await, Vec::<String>::new());
    output
}

fn text(output: &ToolOutput) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// Waits until the container of this run exists and runs, and returns its name.
async fn running(id: &str) -> String {
    let name = format!("proofcell-{id}-tool");
    for _ in 0..200 {
        let found = docker()
            .inspect_container(&name, None::<InspectContainerOptions>)
            .await;
        if found.is_ok_and(|c| c.state.is_some_and(|s| s.running == Some(true))) {
            return name;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("{name} did not start");
}

/// Waits until nothing labelled with this id is left.
async fn gone(id: &str) {
    for _ in 0..100 {
        if labelled(id).await.is_empty() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("left behind: {:?}", labelled(id).await);
}

/// What the program itself finds it can do.
const FROM_INSIDE: &str = r#"
echo uid=$(id -u) gid=$(id -g)
grep -E '^(CapEff|CapPrm|CapBnd|NoNewPrivs|Seccomp):' /proc/self/status | tr -d '\t'
echo interfaces=$(tail -n +3 /proc/net/dev | cut -d: -f1 | tr -d ' ' | sort | tr '\n' ',')
echo routes=$(tail -n +2 /proc/net/route | wc -l)
touch /etc/x 2>/dev/null; echo etc=$?
touch /usr/x 2>/dev/null; echo usr=$?
touch /work/x; echo work=$?
touch /tmp/x; echo tmp=$?
printf '#!/bin/sh\necho ran\n' > /work/run.sh; chmod +x /work/run.sh; /work/run.sh >/dev/null 2>&1; echo exec_work=$?
test -e /var/run/docker.sock; echo sock=$?
echo mem=$(cat /sys/fs/cgroup/memory.max) swap=$(cat /sys/fs/cgroup/memory.swap.max 2>/dev/null || echo none)
echo pids=$(cat /sys/fs/cgroup/pids.max)
echo cpu=$(cat /sys/fs/cgroup/cpu.max)
echo pwd=$(pwd) home=$HOME
echo names=$(env | cut -d= -f1 | sort | tr '\n' ',')
"#;

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn a_tool_runs_locked_down_and_with_no_network() {
    let _shared = EVERYONE.read().await;
    for image in [DEBIAN, ALPINE] {
        there(image).await;
        let report = output(sh(image, FROM_INSIDE)).await;
        let report = format!("{}{}", text(&report), report.stderr);
        println!("{image}:\n{report}");
        let has = |line: &str| {
            assert!(
                report.lines().any(|l| l == line),
                "no `{line}` in {image}\n{report}"
            );
        };
        has("uid=65534 gid=65534");
        has("CapEff:0000000000000000");
        has("CapPrm:0000000000000000");
        has("CapBnd:0000000000000000");
        has("NoNewPrivs:1");
        has("Seccomp:2");
        has("interfaces=lo,");
        has("routes=0");
        has("etc=1");
        has("usr=1");
        has("work=0");
        has("tmp=0");
        has("exec_work=126");
        has("sock=1");
        has("mem=268435456 swap=0");
        has("pids=128");
        has("cpu=100000 100000");
        has("pwd=/work home=/tmp");
        // Nothing of this process's environment.
        assert!(!report.contains("CARGO"), "{report}");
    }

    // Nothing is reached from inside, also where an ordinary container gets through.
    let listener = std::net::TcpListener::bind("0.0.0.0:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let udp = std::net::UdpSocket::bind("0.0.0.0:0").unwrap();
    udp.connect("192.0.2.1:9").unwrap();
    let lan = udp.local_addr().unwrap().ip();
    let targets = [
        "1.1.1.1:443".to_owned(),
        format!("host.docker.internal:{port}"),
        format!("{lan}:{port}"),
        format!("192.168.65.254:{port}"),
    ];
    let control = probe_from_normal_container(&targets, None).await;
    assert_eq!(control["1.1.1.1:443"], "CONNECTED", "control has internet");
    assert_eq!(
        control[&targets[1]], "CONNECTED",
        "control reaches the host"
    );
    let mut command = vec!["node", "-e", PROBE];
    command.extend(targets.iter().map(String::as_str));
    let probe = output(tool(DEBIAN, &command)).await;
    let inside: Value = serde_json::from_slice(&probe.stdout)
        .unwrap_or_else(|e| panic!("{e}: {} {}", text(&probe), probe.stderr));
    println!("from the tool: {inside}");
    for target in &targets {
        assert_ne!(inside[target], "CONNECTED", "{target} must be unreachable");
    }
    assert!(inside["dns"].as_str().unwrap().starts_with("failed"));
    assert_eq!(inside["defaultRoutes"], 0);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn docker_is_told_to_give_a_tool_nothing() {
    let _shared = EVERYONE.read().await;
    let before = others().await;
    let mut spec = tool(ALPINE, &["sleep", "30"]);
    spec.env.insert("TOOL_SAYS".to_owned(), "hello".to_owned());
    let id = spec.id.clone();
    let _cleanup = Cleanup(id.clone());
    there(ALPINE).await;
    let run = tokio::spawn(run_tool(spec, guard(), Arc::new(MemorySink::default())));
    let name = running(&id).await;
    let container = docker()
        .inspect_container(&name, None::<InspectContainerOptions>)
        .await
        .unwrap();
    let host = container.host_config.unwrap();
    assert_eq!(host.network_mode.as_deref(), Some("none"));
    assert_eq!(host.binds.unwrap_or_default(), Vec::<String>::new());
    assert!(host.mounts.unwrap_or_default().is_empty());
    assert!(container.mounts.unwrap_or_default().is_empty());
    assert_eq!(host.privileged, Some(false));
    assert_eq!(host.readonly_rootfs, Some(true));
    assert_eq!(host.cap_drop, Some(vec!["ALL".to_owned()]));
    assert!(host.cap_add.unwrap_or_default().is_empty());
    assert_eq!(host.memory, Some(256 * MIB as i64));
    assert_eq!(host.memory_swap, host.memory);
    assert_eq!(host.pids_limit, Some(128));
    assert_eq!(host.log_config.unwrap().typ.as_deref(), Some("none"));
    let labels = container.config.unwrap().labels.unwrap();
    assert_eq!(labels["proofcell"], "1");
    assert_eq!(labels["proofcell.sandbox"], id);
    assert_eq!(labels["proofcell.instance"], id);

    // `destroy` removes it as it removes a sandbox.
    destroy(&id).await.unwrap();
    let ended = run.await.unwrap();
    assert!(ended.is_err(), "{ended:?}");
    assert_eq!(labelled(&id).await, Vec::<String>::new());
    assert_eq!(others().await, before);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn a_tool_gets_its_files_and_says_what_it_found() {
    let _shared = EVERYONE.read().await;
    for image in [DEBIAN, ALPINE] {
        there(image).await;
        let long = format!("deep/{}/{}.py", "a".repeat(90), "b".repeat(90));
        let script = format!(
            "cat main.py {long}; wc -c < app/data.bin; echo $GREETING; echo to-stderr >&2; exit 3"
        );
        let mut spec = sh(image, &script);
        spec.files = vec![
            ("main.py".to_owned(), b"first\n".to_vec()),
            (long, b"second\n".to_vec()),
            ("app/data.bin".to_owned(), vec![0; 3 * MIB as usize]),
        ];
        spec.env
            .insert("GREETING".to_owned(), "hi there".to_owned());
        let said = output(spec).await;
        assert_eq!(text(&said), "first\nsecond\n3145728\nhi there\n", "{image}");
        assert_eq!(said.stderr, "to-stderr\n", "{image}");
        assert_eq!(said.exit_code, Some(3), "{image}");
        assert!(!said.timed_out && !said.truncated, "{image}");
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn a_tool_that_says_too_much_is_cut_and_one_that_takes_too_much_is_stopped() {
    let _shared = EVERYONE.read().await;
    there(ALPINE).await;
    let said = output(sh(ALPINE, "yes | head -c 20000000; echo done >&2")).await;
    assert_eq!(said.stdout.len(), 16 * MIB as usize);
    assert!(said.truncated);
    assert_eq!(said.exit_code, Some(0));
    assert_eq!(said.stderr, "done\n");

    // A variable that only grows.
    let mut hog = sh(ALPINE, "x=a; while :; do x=$x$x; done");
    hog.memory_bytes = 64 * MIB;
    let said = output(hog).await;
    println!("{:?} {}", said.exit_code, said.stderr);
    assert!(!said.timed_out);
    assert_ne!(said.exit_code, Some(0));

    // Files that do not fit into the memory it may use.
    let mut big = tool(ALPINE, &["true"]);
    big.memory_bytes = 32 * MIB;
    big.files = vec![("big.bin".to_owned(), vec![1; 64 * MIB as usize])];
    let _cleanup = Cleanup(big.id.clone());
    let id = big.id.clone();
    let failed = run_tool(big, guard(), Arc::new(MemorySink::default())).await;
    println!("{failed:?}");
    assert!(failed.is_err());
    assert_eq!(labelled(&id).await, Vec::<String>::new());
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn a_tool_that_takes_too_long_is_stopped() {
    let _shared = EVERYONE.read().await;
    for image in [DEBIAN, ALPINE] {
        there(image).await;
        let mut spec = sh(image, "echo started; sleep 60");
        spec.timeout = Duration::from_secs(3);
        let started = std::time::Instant::now();
        let said = output(spec).await;
        assert!(said.timed_out, "{image}: {said:?}");
        assert_eq!(said.exit_code, None);
        assert_eq!(text(&said), "started\n");
        assert!(started.elapsed() < Duration::from_secs(20), "{image}");
    }
}

/// The server dies while a tool runs: no `Drop` and no task of ours does anything more.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn a_tool_stops_by_itself_without_us_and_is_found_as_an_orphan() {
    let _alone = EVERYONE.write().await;
    for image in [DEBIAN, ALPINE] {
        there(image).await;
        let mut spec = tool(image, &["sleep", "600"]);
        spec.timeout = Duration::from_secs(8);
        let (id, name) = (spec.id.clone(), format!("proofcell-{}-tool", spec.id));
        let _cleanup = Cleanup(id.clone());
        // A runtime of its own, which ends with the run still going: its tasks just stop.
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async {
                let id = spec.id.clone();
                tokio::spawn(run_tool(spec, guard(), Arc::new(MemorySink::default())));
                running(&id).await;
            });
            runtime.shutdown_background();
        })
        .join()
        .unwrap();
        let state = async || {
            docker()
                .inspect_container(&name, None::<InspectContainerOptions>)
                .await
                .unwrap()
                .state
                .unwrap()
        };
        let now = state().await;
        assert_eq!(now.running, Some(true), "{image}: not running: {now:?}");
        // 8 s of its own, 5 more for the backstop, and a margin.
        tokio::time::sleep(Duration::from_secs(14)).await;
        assert_eq!(
            state().await.running,
            Some(false),
            "{image}: still running after its time"
        );
        assert_eq!(cleanup_orphans(&id).await.unwrap(), 1);
        assert_eq!(labelled(&id).await, Vec::<String>::new());
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn a_tool_run_that_is_dropped_leaves_nothing() {
    let _shared = EVERYONE.read().await;
    there(ALPINE).await;
    for millis in [0, 30, 150, 400, 900, 2500] {
        let spec = tool(ALPINE, &["sleep", "60"]);
        let id = spec.id.clone();
        let _cleanup = Cleanup(id.clone());
        let run = run_tool(spec, guard(), Arc::new(MemorySink::default()));
        let ended = tokio::time::timeout(Duration::from_millis(millis), run).await;
        assert!(ended.is_err(), "ended after {millis} ms: {ended:?}");
        // Long enough for a request that was on its way to be carried out.
        tokio::time::sleep(Duration::from_secs(3)).await;
        gone(&id).await;
        println!("dropped after {millis} ms: nothing left");
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn the_kill_switch_stops_a_tool_and_refuses_the_next() {
    let _shared = EVERYONE.read().await;
    there(ALPINE).await;
    let audit = std::env::temp_dir().join(format!("pc-sandbox-test-{}.jsonl", new_id()));
    let guard = Guard::new(&audit);
    let spec = tool(ALPINE, &["sleep", "60"]);
    let id = spec.id.clone();
    let _cleanup = Cleanup(id.clone());
    let run = tokio::spawn(run_tool(
        spec,
        guard.clone(),
        Arc::new(MemorySink::default()),
    ));
    running(&id).await;
    let engaged = std::time::Instant::now();
    guard.engage_kill_switch();
    let error = run.await.unwrap().unwrap_err();
    assert!(error.to_string().contains("kill switch"), "{error:#}");
    assert!(engaged.elapsed() < Duration::from_secs(10));
    assert_eq!(labelled(&id).await, Vec::<String>::new());

    let next = tool(ALPINE, &["true"]);
    let next_id = next.id.clone();
    let _cleanup = Cleanup(next_id.clone());
    let refused = run_tool(next, guard.clone(), Arc::new(MemorySink::default())).await;
    assert!(refused.unwrap_err().to_string().contains("kill switch"));
    assert_eq!(labelled(&next_id).await, Vec::<String>::new());

    let written = std::fs::read_to_string(&audit).unwrap();
    let lines: Vec<Value> = written
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let said = |sandbox: &str, action: &str, allowed: bool| {
        lines
            .iter()
            .any(|l| l["sandbox"] == sandbox && l["action"] == action && l["allowed"] == allowed)
    };
    assert!(said(&id, "sandbox.create", true), "{written}");
    assert!(said(&id, "tool.run", true), "{written}");
    assert!(said(&id, "tool.start", true), "{written}");
    assert!(said(&next_id, "sandbox.create", false), "{written}");
    std::fs::remove_file(audit).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn an_image_is_never_downloaded_by_a_run() {
    let _shared = EVERYONE.read().await;
    let missing = "proofcell-no-such-image:1";
    assert!(!has_image(missing).await.unwrap());
    let spec = tool(missing, &["true"]);
    let id = spec.id.clone();
    let failed = run_tool(spec, guard(), Arc::new(MemorySink::default())).await;
    let error = format!("{:#}", failed.unwrap_err());
    assert!(error.contains("has to be downloaded first"), "{error}");
    assert_eq!(labelled(&id).await, Vec::<String>::new());

    let killed = guard();
    killed.engage_kill_switch();
    let refused = pull_image("hello-world:latest-of-nothing", killed).await;
    assert!(refused.unwrap_err().to_string().contains("kill switch"));
    // A download that cannot succeed says why.
    let failed = pull_image("proofcell.invalid/nothing:1", guard()).await;
    assert!(failed.is_err());
}

/// A download by digest, which is how pinned images are named. 13 kB, removed again if it
/// was not there before.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Docker"]
async fn an_image_named_by_its_digest_is_downloaded() {
    let _shared = EVERYONE.read().await;
    let found = docker()
        .inspect_image("hello-world:latest", None::<InspectImageOptions>)
        .await;
    let had = found.is_ok();
    if !had {
        pull_image("hello-world:latest", guard()).await.unwrap();
    }
    let digest = docker()
        .inspect_image("hello-world:latest", None::<InspectImageOptions>)
        .await
        .unwrap()
        .repo_digests
        .unwrap()
        .remove(0);
    let pinned = digest.replace('@', ":latest@");
    assert!(has_image(&pinned).await.unwrap(), "{pinned}");
    pull_image(&pinned, guard()).await.unwrap();
    if !had {
        let options = RemoveImageOptionsBuilder::default().build();
        docker()
            .remove_image("hello-world:latest", Some(options), None)
            .await
            .unwrap();
        assert!(!has_image(&pinned).await.unwrap());
        // Now a real download by the digest.
        pull_image(&pinned, guard()).await.unwrap();
        assert!(has_image(&pinned).await.unwrap());
        let options = RemoveImageOptionsBuilder::default().build();
        docker()
            .remove_image(&digest, Some(options), None)
            .await
            .unwrap();
    }
}
