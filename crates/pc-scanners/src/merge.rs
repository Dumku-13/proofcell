//! One list out of two source scans: our own and Semgrep's.

use crate::StaticScan;
use pc_core::Finding;

/// Lines a dangerous call can start above the argument that Semgrep points at.
const CALL_LINES: u32 = 4;
const DANGEROUS_CALL: &str = "static.dangerous-call";

/// Most severe first, then by place.
pub(crate) fn sort(findings: &mut [Finding]) {
    findings.sort_by(|a, b| {
        b.severity
            .cmp(&a.severity)
            .then_with(|| a.file.cmp(&b.file))
            .then_with(|| a.line.cmp(&b.line))
    });
}

/// The last line of the dangerous code a finding shows.
fn last_line(finding: &Finding) -> Option<u32> {
    let sink = finding.evidence.trace.last()?;
    Some(sink.line + sink.code.lines().count().saturating_sub(1) as u32)
}

/// How far apart two findings are, if they can be about the same problem.
fn distance(own: &Finding, other: &Finding) -> Option<u32> {
    if own.rule_id != other.rule_id || own.file != other.file {
        return None;
    }
    let (line, start) = (own.line?, other.line?);
    if line == start {
        return Some(0);
    }
    // A call over several lines: ours is where it starts, theirs where the argument is.
    let other_input = own.param.is_some() && other.param.is_some() && own.param != other.param;
    let near = line + CALL_LINES >= start && line <= last_line(other).unwrap_or(start);
    (near && !other_input).then(|| start.abs_diff(line))
}

/// What both found is one finding, ours, saying that Semgrep found it too.
pub fn merge(own: StaticScan, other: StaticScan) -> StaticScan {
    let mut findings = own.findings;
    let mut taken = vec![false; findings.len()];
    let mut added = Vec::new();
    // The closest pairs first, so that two calls next to each other keep their own.
    let mut pairs: Vec<(u32, usize, usize)> = Vec::new();
    for (mine, a) in findings.iter().enumerate() {
        for (theirs, b) in other.findings.iter().enumerate() {
            if let Some(apart) = distance(a, b) {
                pairs.push((apart, mine, theirs));
            }
        }
    }
    pairs.sort_unstable();
    let mut matched = vec![false; other.findings.len()];
    for (_, mine, theirs) in pairs {
        if !taken[mine] && !matched[theirs] {
            taken[mine] = true;
            matched[theirs] = true;
            findings[mine]
                .description
                .push_str(" Semgrep found it too.");
        }
    }
    for (found, matched) in other.findings.into_iter().zip(matched) {
        if !matched {
            added.push(found);
        }
    }
    // "No input was traced to this call" is not true where Semgrep traced one.
    findings.retain(|mine| {
        mine.rule_id != DANGEROUS_CALL
            || !added.iter().any(|b| {
                b.file == mine.file && b.line == mine.line && b.rule_id.ends_with("-injection")
            })
    });
    findings.extend(added);
    sort(&mut findings);

    let mut files_read = own.files_read;
    files_read.extend(other.files_read);
    files_read.sort();
    files_read.dedup();
    let mut skipped = own.skipped;
    skipped.extend(other.skipped);
    skipped.sort();
    skipped.dedup();
    StaticScan {
        findings,
        files_read,
        skipped,
    }
}
