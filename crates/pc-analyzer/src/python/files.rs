//! Which Python files are the project's own, and reading them.

use crate::stack::PYTHON_SKIP_DIRS;
use anyhow::{Context, Result};
use pc_js::SourceFile;
use std::path::Path;
use tree_sitter::Parser;

const MAX_BYTES: u64 = 1024 * 1024;
/// More than any application has.
const MAX_FILES: usize = 4_000;
const OTHER_SKIP_DIRS: [&str; 4] = ["node_modules", ".git", "dist", "build"];

/// The project's own `.py` files, sorted, without virtual environments, builds and tools.
pub(crate) fn source_files(root: &Path) -> Vec<String> {
    let mut files: Vec<String> = ignore::WalkBuilder::new(root)
        .standard_filters(false)
        .follow_links(false)
        .filter_entry(|e| {
            if e.depth() == 0 || !e.file_type().is_some_and(|t| t.is_dir()) {
                return true;
            }
            let name = e.file_name().to_string_lossy();
            !(PYTHON_SKIP_DIRS.contains(&name.as_ref())
                || OTHER_SKIP_DIRS.contains(&name.as_ref())
                // A virtual environment under any name.
                || e.path().join("pyvenv.cfg").is_file())
        })
        .build()
        .flatten()
        .filter(|e| e.file_type().is_some_and(|t| t.is_file()))
        .filter(|e| e.path().extension().is_some_and(|x| x == "py"))
        .filter(|e| e.metadata().is_ok_and(|m| m.len() <= MAX_BYTES))
        .filter_map(|e| pc_js::relative(root, e.path()))
        .collect();
    files.sort();
    if files.len() > MAX_FILES {
        tracing::warn!("only the first {MAX_FILES} Python files are read");
        files.truncate(MAX_FILES);
    }
    files
}

/// Parses one file. Broken syntax still gives a tree with error nodes.
pub(crate) fn parse(path: &str, source: String) -> Result<SourceFile> {
    let mut parser = Parser::new();
    parser.set_language(&tree_sitter_python::LANGUAGE.into())?;
    let tree = parser.parse(&source, None).context("parser gave no tree")?;
    Ok(SourceFile {
        path: path.to_owned(),
        source,
        tree,
    })
}

pub(crate) fn parse_files(root: &Path) -> Vec<SourceFile> {
    let paths = source_files(root);
    let parsed = pc_js::on_threads(&paths, |path| {
        let source = std::fs::read(root.join(path)).with_context(|| format!("read {path}"))?;
        let source = String::from_utf8_lossy(&source);
        parse(path, source.trim_start_matches('\u{feff}').to_owned())
    });
    parsed
        .into_iter()
        .zip(paths)
        .filter_map(|(file, path)| match file {
            Ok(file) => Some(file),
            Err(e) => {
                tracing::warn!("skipped {path}: {e:#}");
                None
            }
        })
        .collect()
}

/// Tests are not part of the running app.
pub(crate) fn is_test_file(path: &str) -> bool {
    let mut parts = path.split('/').rev();
    let name = parts.next().unwrap_or_default();
    name.starts_with("test_")
        || name.ends_with("_test.py")
        || name == "conftest.py"
        || parts.any(|d| matches!(d, "tests" | "test"))
}
