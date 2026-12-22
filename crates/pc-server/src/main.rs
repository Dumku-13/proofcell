use anyhow::{Context, Result};
use clap::Parser;
use pc_server::{api, real::RealEngine, state::AppState};
use std::io::ErrorKind;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;

/// Proofcell: security-test one endpoint of your own project in an isolated sandbox.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// Port on 127.0.0.1. The server never listens on other interfaces.
    #[arg(long, env = "PROOFCELL_PORT", default_value_t = 7878)]
    port: u16,
    /// Database, audit log and copies of imported projects.
    #[arg(long, env = "PROOFCELL_DATA", default_value = ".proofcell")]
    data: PathBuf,
    /// Folder with the built UI.
    #[arg(long, env = "PROOFCELL_UI", default_value = "ui/dist")]
    ui: PathBuf,
    /// Open the UI in the default browser.
    #[arg(long)]
    open: bool,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,sqlx=warn".into()),
        )
        .init();
    let args = Args::parse();
    // Bind before anything else. A second instance must stop here, before it treats
    // the first one's sandboxes as leftovers.
    let in_use = || {
        format!(
            "port {} is in use. Is Proofcell already running?",
            args.port
        )
    };
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, args.port))
        .await
        .with_context(in_use)?;
    // Browsers may try IPv6 first. Holding both addresses means nobody else can answer there.
    let listener6 = match TcpListener::bind((Ipv6Addr::LOCALHOST, args.port)).await {
        Ok(l) => Some(l),
        Err(e) if e.kind() == ErrorKind::AddrInUse => return Err(e).with_context(in_use),
        Err(e) => {
            tracing::info!("IPv6 is not available: {e}");
            None
        }
    };

    let open = args.open;
    let data = std::path::absolute(&args.data)?;
    // The data folder identifies an installation. It survives restarts, so what a crash
    // left behind is found again.
    let instance = pc_core::Finding::fingerprint_of(&[&data.to_string_lossy()]);
    let state = AppState::new(data, args.port, Arc::new(RealEngine { instance })).await?;
    let sweep = state.clone();
    tokio::spawn(async move {
        if sweep.engine.docker_version().await.is_none() {
            return tracing::warn!("Docker is not running. Analysis works, sandboxes do not.");
        }
        match sweep.engine.cleanup_orphans().await {
            Ok(0) => {}
            Ok(n) => tracing::info!("removed {n} leftovers of an earlier run"),
            Err(e) => tracing::warn!("could not remove leftovers: {e:#}"),
        }
    });

    let ui = args.ui.join("index.html").is_file().then_some(args.ui);
    if ui.is_none() {
        tracing::warn!("No built UI found. Run `pnpm build` in ui/, or use the API only.");
    }
    let link = format!(
        "http://{}:{}/?token={}",
        api::UI_HOST,
        args.port,
        state.token
    );
    println!("\nProofcell is ready. Open this link:\n\n  {link}\n");
    if open {
        open_browser(&link);
    }
    let app = api::router(state.clone(), ui);
    tokio::select! {
        served = axum::serve(listener, app.clone()) => served?,
        served = async {
            match listener6 {
                Some(l) => axum::serve(l, app).await,
                None => std::future::pending().await,
            }
        } => served?,
        _ = tokio::signal::ctrl_c() => {
            tracing::info!("stopping, removing sandboxes");
            state.cancel_all();
            for _ in 0..60 {
                if !state.has_runs(None) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        }
    }
    Ok(())
}

fn open_browser(url: &str) {
    let (program, first): (_, &[&str]) = if cfg!(windows) {
        ("rundll32", &["url.dll,FileProtocolHandler"])
    } else if cfg!(target_os = "macos") {
        ("open", &[])
    } else {
        ("xdg-open", &[])
    };
    if let Err(e) = std::process::Command::new(program)
        .args(first)
        .arg(url)
        .spawn()
    {
        tracing::warn!("could not open the browser: {e}");
    }
}
