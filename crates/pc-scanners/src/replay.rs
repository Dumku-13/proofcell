//! Judging a replayed request.

use pc_core::{Finding, HttpResponse};

/// Does this response to the finding's own request still show the problem?
/// `None` when a response alone cannot tell.
pub fn reproduces(finding: &Finding, response: &HttpResponse) -> Option<bool> {
    let _ = (finding, response);
    None
}
