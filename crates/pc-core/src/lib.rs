//! Shared contracts for Proofcell. Every crate talks through these types.
//! Changing a type here changes the HTTP API: keep `API.md` in step.

pub mod events;
pub mod guard;
pub mod model;
pub mod target;
mod verdict;

pub use events::{EventKind, EventSink, MemorySink, NullSink, SessionEvent};
pub use guard::{Guard, GuardError};
pub use model::*;
pub use target::{Callback, Canary, CanaryKind, HttpRequest, HttpResponse, Target, TargetError};
pub use verdict::SEMGREP_CHECK;
