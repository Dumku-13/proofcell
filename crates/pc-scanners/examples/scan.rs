//! Runs `run_static` against a real project directory and prints timing
//! plus the finding list, for profiling and before/after comparison on a
//! change to the static scanner. Not part of the library's public surface.
//!
//! Usage: cargo run -p pc-scanners --release --example scan -- <project-dir>

use std::time::Instant;

fn main() {
    let root = std::env::args()
        .nth(1)
        .unwrap_or_else(|| panic!("usage: scan <project-dir>"));
    let root = std::path::Path::new(&root);

    let start = Instant::now();
    let scan = pc_scanners::run_static(root, uuid::Uuid::nil()).unwrap_or_else(|e| {
        panic!("scan failed: {e:#}");
    });
    let elapsed = start.elapsed();

    eprintln!(
        "files_read={} skipped={} findings={} elapsed={:.3}s",
        scan.files_read.len(),
        scan.skipped.len(),
        scan.findings.len(),
        elapsed.as_secs_f64()
    );
    for (file, reason) in &scan.skipped {
        eprintln!("skipped: {file}: {reason}");
    }

    let mut rows: Vec<(String, String, u32, String)> = scan
        .findings
        .iter()
        .map(|f| {
            (
                f.rule_id.clone(),
                f.file.clone().unwrap_or_default(),
                f.line.unwrap_or(0),
                format!("{:?}", f.severity),
            )
        })
        .collect();
    rows.sort();
    for (rule, file, line, severity) in rows {
        println!("{rule}\t{file}\t{line}\t{severity}");
    }
}
