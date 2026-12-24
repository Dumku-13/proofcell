//! Black-box detectors. Every request goes through [`Runner::send`], which caps
//! the volume, reports it, and watches for planted canaries.

mod access;
mod canary;
mod extras;
mod injection;
mod nosql;
mod request;
mod response;
mod runner;
mod ssti;
mod validation;
mod values;

use pc_core::{Endpoint, EventSink, Finding, ProjectConfig, Suite, Target};
use uuid::Uuid;

pub(crate) use extras::redirects_to_our_host;
pub(crate) use response::{sql_error, stack_trace};
use runner::{Runner, Stop};

pub struct DynamicContext<'a> {
    pub project_id: Uuid,
    pub session_id: Uuid,
    pub endpoint: &'a Endpoint,
    /// Every endpoint of the project, to tell what guards this one from what runs everywhere.
    pub endpoints: &'a [Endpoint],
    pub config: &'a ProjectConfig,
    pub suites: &'a [Suite],
    pub target: &'a dyn Target,
    pub sink: &'a dyn EventSink,
}

/// Runs the selected suites against one endpoint. Emits `request`, `response`,
/// `check`, `matrix` and `finding` events, and stops as soon as the guard
/// refuses a request -- which this then reports as an error, not a quiet
/// `Ok`, so a run the guard cut short never reads as having completed.
pub async fn run_dynamic(ctx: DynamicContext<'_>) -> anyhow::Result<Vec<Finding>> {
    let mut runner = Runner::new(ctx);
    if let Err(Stop::Refused(reason)) = run_suites(&mut runner).await {
        runner.abort(&reason);
        anyhow::bail!("testing stopped: {reason}");
    }
    Ok(runner.into_findings())
}

async fn run_suites(r: &mut Runner<'_>) -> Result<(), Stop> {
    let baseline = request::establish(r).await?;
    if r.wants(Suite::Injection) {
        injection::run(r, &baseline).await?;
        extras::run(r, &baseline).await?;
        nosql::run(r, &baseline).await?;
        ssti::run(r, &baseline).await?;
    }
    if r.wants(Suite::Validation) {
        validation::run(r, &baseline).await?;
    }
    if r.wants(Suite::Authentication) || r.wants(Suite::Authorization) {
        access::run(r, &baseline).await?;
    }
    // Last, so it sees every canary that leaked during any earlier check.
    if r.wants(Suite::Canary) {
        canary::run(r, &baseline).await?;
    }
    Ok(())
}
