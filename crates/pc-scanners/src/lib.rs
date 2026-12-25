//! Detectors. [`run_dynamic`] attacks one endpoint through a sandboxed
//! [`Target`](pc_core::Target); [`run_static`] traces request input to dangerous
//! calls in the source.
//!
//! Every dynamic detector reports a [`CheckResult`](pc_core::CheckResult), and a
//! check that was never really exercised is `inconclusive`, not `passed`.

mod dynamic;
mod merge;
mod replay;
pub mod semgrep;
mod statics;

pub use dynamic::{DynamicContext, run_dynamic};
pub use merge::merge;
pub use replay::reproduces;
pub use statics::{StaticScan, run_static, run_static_for};
