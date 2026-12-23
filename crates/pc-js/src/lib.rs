//! JavaScript and TypeScript groundwork shared by the analyzer and the white-box
//! scanner: which files count, how to parse them, and where an import leads.

use anyhow::{Context, Result};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use tree_sitter::{Language, Node, Parser, Tree};

const EXTENSIONS: [&str; 8] = ["js", "cjs", "mjs", "jsx", "ts", "cts", "mts", "tsx"];

/// Folders that are never the project's own source.
pub const SKIP_DIRS: [&str; 8] = [
    "node_modules",
    ".git",
    "dist",
    "build",
    "coverage",
    ".next",
    "out",
    "vendor",
];

pub struct SourceFile {
    /// Relative to the root, forward slashes.
    pub path: String,
    pub source: String,
    pub tree: Tree,
}

impl SourceFile {
    pub fn root(&self) -> Node<'_> {
        self.tree.root_node()
    }

    pub fn text(&self, node: Node<'_>) -> &str {
        self.source.get(node.byte_range()).unwrap_or_default()
    }

    /// 1-based line of a node.
    pub fn line(&self, node: Node<'_>) -> u32 {
        node.start_position().row as u32 + 1
    }

    /// The trimmed source line, for evidence.
    pub fn line_text(&self, line: u32) -> &str {
        self.source
            .lines()
            .nth(line.saturating_sub(1) as usize)
            .unwrap_or_default()
            .trim()
    }
}

fn language(path: &Path) -> Option<Language> {
    match path.extension()?.to_str()? {
        "js" | "cjs" | "mjs" | "jsx" => Some(tree_sitter_javascript::LANGUAGE.into()),
        "ts" | "cts" | "mts" => Some(tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into()),
        "tsx" => Some(tree_sitter_typescript::LANGUAGE_TSX.into()),
        _ => None,
    }
}

/// Parses one file. Broken syntax still gives a tree with error nodes.
pub fn parse(path: &str, source: String) -> Result<SourceFile> {
    let lang = language(Path::new(path)).with_context(|| format!("not JavaScript: {path}"))?;
    let mut parser = Parser::new();
    parser.set_language(&lang)?;
    let tree = parser.parse(&source, None).context("parser gave no tree")?;
    Ok(SourceFile {
        path: path.to_owned(),
        source,
        tree,
    })
}

pub fn parse_file(root: &Path, path: &str) -> Result<SourceFile> {
    let source =
        std::fs::read_to_string(root.join(path)).with_context(|| format!("read {path}"))?;
    parse(path, source)
}

/// Reading many files is mostly waiting, but a machine that builds and runs sandboxes has
/// other things to do.
const THREADS: usize = 4;
/// As much as a program's first thread has, so that nothing that works there fails here.
const THREAD_STACK: usize = 8 * 1024 * 1024;

/// `work` on each of `items`, on a few threads. The results are in the order of `items`.
pub fn on_threads<T: Sync, R: Send>(items: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let threads = std::thread::available_parallelism()
        .map_or(1, std::num::NonZero::get)
        .min(THREADS)
        .min(items.len());
    let next = AtomicUsize::new(0);
    // Each takes the next item that nobody has, so one slow file holds up one thread.
    let take = || {
        let mut done = Vec::new();
        loop {
            let at = next.fetch_add(1, Ordering::Relaxed);
            let Some(item) = items.get(at) else {
                return done;
            };
            done.push((at, work(item)));
        }
    };
    let mut done = std::thread::scope(|scope| {
        let others: Vec<_> = (1..threads)
            .filter_map(|_| {
                let thread = std::thread::Builder::new().stack_size(THREAD_STACK);
                // Without another thread, this one does it all.
                thread.spawn_scoped(scope, take).ok()
            })
            .collect();
        let mut done = take();
        for other in others {
            match other.join() {
                Ok(more) => done.extend(more),
                Err(panic) => std::panic::resume_unwind(panic),
            }
        }
        done
    });
    done.sort_by_key(|(at, _)| *at);
    done.into_iter().map(|(_, result)| result).collect()
}

/// [`parse_file`] for each path, on a few threads, in the order given.
pub fn parse_files(root: &Path, paths: &[String]) -> Vec<Result<SourceFile>> {
    on_threads(paths, |path| parse_file(root, path))
}

const MAX_SOURCE_BYTES: u64 = 1024 * 1024;

/// The project's own JS/TS files, sorted, without dependencies, build output,
/// type declarations or files over 1 MiB.
pub fn source_files(root: &Path) -> Vec<String> {
    own_files(root, |size| size <= MAX_SOURCE_BYTES)
}

/// Files that [`source_files`] leaves out only because of their size.
pub fn oversized_files(root: &Path) -> Vec<String> {
    own_files(root, |size| size > MAX_SOURCE_BYTES)
}

fn own_files(root: &Path, wanted: impl Fn(u64) -> bool) -> Vec<String> {
    let mut files: Vec<String> = ignore::WalkBuilder::new(root)
        .standard_filters(false)
        .follow_links(false)
        .filter_entry(|e| {
            !(e.file_type().is_some_and(|t| t.is_dir())
                && e.file_name()
                    .to_str()
                    .is_some_and(|n| SKIP_DIRS.contains(&n)))
        })
        .build()
        .flatten()
        .filter(|e| e.file_type().is_some_and(|t| t.is_file()))
        .filter(|e| language(e.path()).is_some())
        .filter(|e| e.metadata().is_ok_and(|m| wanted(m.len())))
        .filter_map(|e| relative(root, e.path()))
        .filter(|p| {
            ![".d.ts", ".d.mts", ".d.cts", ".min.js"]
                .iter()
                .any(|s| p.ends_with(s))
        })
        .collect();
    files.sort();
    files
}

/// `path` relative to `root` with forward slashes, or `None` if it is outside.
pub fn relative(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    let parts: Option<Vec<&str>> = rel.components().map(|c| c.as_os_str().to_str()).collect();
    Some(parts?.join("/"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Import {
    /// A file in the project.
    File(String),
    /// An npm package name, scope included, subpath removed.
    Package(String),
    /// A Node built-in, without the `node:` prefix.
    Builtin(String),
    /// Relative, but nothing is there.
    Missing(String),
}

/// Resolves an import specifier written in `from` (relative path) like Node does,
/// plus the TypeScript habit of writing `./x.js` for `./x.ts`.
pub fn resolve(root: &Path, from: &str, specifier: &str) -> Import {
    if let Some(name) = specifier.strip_prefix("node:") {
        return Import::Builtin(name.to_owned());
    }
    if !specifier.starts_with('.') {
        if BUILTINS.contains(&specifier.split('/').next().unwrap_or(specifier)) {
            return Import::Builtin(specifier.to_owned());
        }
        let parts = if specifier.starts_with('@') { 2 } else { 1 };
        let name = specifier
            .split('/')
            .take(parts)
            .collect::<Vec<_>>()
            .join("/");
        return Import::Package(name);
    }
    let base = Path::new(from)
        .parent()
        .unwrap_or(Path::new(""))
        .join(specifier);
    let missing = || Import::Missing(specifier.to_owned());
    let Some(base) = normalize(&base) else {
        return missing();
    };
    let mut candidates = vec![base.clone()];
    let text = base.to_string_lossy().into_owned();
    candidates.extend(
        EXTENSIONS
            .iter()
            .map(|e| PathBuf::from(format!("{text}.{e}"))),
    );
    candidates.push(PathBuf::from(format!("{text}.json")));
    for (js, ts) in [
        (".js", ".ts"),
        (".js", ".tsx"),
        (".jsx", ".tsx"),
        (".mjs", ".mts"),
        (".cjs", ".cts"),
    ] {
        if let Some(stem) = text.strip_suffix(js) {
            candidates.push(PathBuf::from(format!("{stem}{ts}")));
        }
    }
    candidates.extend(EXTENSIONS.iter().map(|e| base.join(format!("index.{e}"))));
    candidates
        .iter()
        .find(|c| root.join(c).is_file())
        .and_then(|c| relative(Path::new(""), c))
        .map_or_else(missing, Import::File)
}

/// Resolves `..` without touching the disk. `None` if it climbs out of the root.
fn normalize(path: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::Normal(p) => out.push(p),
            Component::ParentDir => {
                if !out.pop() {
                    return None;
                }
            }
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(out)
}

/// The value of a string literal or a template without substitutions.
pub fn string_value(file: &SourceFile, node: Node<'_>) -> Option<String> {
    let constant = node.kind() == "string"
        || (node.kind() == "template_string"
            && node
                .named_children(&mut node.walk())
                .all(|c| c.kind() != "template_substitution"));
    let text = file.text(node);
    (constant && text.len() >= 2).then(|| text[1..text.len() - 1].to_owned())
}

/// Visits `node` and everything below it, parents first.
pub fn walk<'t>(node: Node<'t>, visit: &mut dyn FnMut(Node<'t>)) {
    let mut stack = vec![node];
    while let Some(node) = stack.pop() {
        visit(node);
        let children: Vec<_> = node.named_children(&mut node.walk()).collect();
        stack.extend(children.into_iter().rev());
    }
}

const BUILTINS: [&str; 42] = [
    "assert",
    "async_hooks",
    "buffer",
    "child_process",
    "cluster",
    "console",
    "constants",
    "crypto",
    "dgram",
    "diagnostics_channel",
    "dns",
    "domain",
    "events",
    "fs",
    "http",
    "http2",
    "https",
    "inspector",
    "module",
    "net",
    "os",
    "path",
    "perf_hooks",
    "process",
    "punycode",
    "querystring",
    "readline",
    "repl",
    "stream",
    "string_decoder",
    "sys",
    "timers",
    "tls",
    "trace_events",
    "tty",
    "url",
    "util",
    "v8",
    "vm",
    "wasi",
    "worker_threads",
    "zlib",
];

#[cfg(test)]
mod tests {
    #[test]
    fn work_done_on_threads_comes_back_in_order() {
        let items: Vec<usize> = (0..500).collect();
        // The first ones take longest, so they finish last.
        let found = super::on_threads(&items, |&i| {
            std::thread::sleep(std::time::Duration::from_micros(500 - i as u64));
            i * 2
        });
        assert_eq!(found, (0..1000).step_by(2).collect::<Vec<_>>());
        assert_eq!(super::on_threads::<usize, usize>(&[], |_| 0), []);
        assert_eq!(super::on_threads(&[7], |&i| i), [7]);
    }

    #[test]
    fn parsed_files_keep_their_places_and_a_failed_one_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.js"), "a()").unwrap();
        std::fs::write(dir.path().join("c.ts"), "const c: number = 1").unwrap();
        let paths = ["a.js", "b.js", "c.ts"].map(str::to_owned);
        let parsed = super::parse_files(dir.path(), &paths);
        let of: Vec<Result<&str, String>> = parsed
            .iter()
            .map(|p| match p {
                Ok(file) => Ok(file.path.as_str()),
                Err(e) => Err(format!("{e:#}")),
            })
            .collect();
        assert_eq!((&of[0], &of[2]), (&Ok("a.js"), &Ok("c.ts")));
        assert!(of[1].as_ref().is_err_and(|e| e.starts_with("read b.js")));
    }

    use super::*;
    use std::fs;

    #[test]
    fn resolves_files_packages_builtins_and_missing() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("routes")).unwrap();
        fs::create_dir_all(dir.path().join("lib")).unwrap();
        for f in ["db.js", "routes/users.ts", "lib/index.js"] {
            fs::write(dir.path().join(f), "").unwrap();
        }
        let r = |s: &str| resolve(dir.path(), "routes/users.ts", s);
        assert_eq!(r("../db"), Import::File("db.js".into()));
        assert_eq!(r("../lib"), Import::File("lib/index.js".into()));
        assert_eq!(r("./users.js"), Import::File("routes/users.ts".into()));
        assert_eq!(r("node:fs/promises"), Import::Builtin("fs/promises".into()));
        assert_eq!(r("fs"), Import::Builtin("fs".into()));
        assert_eq!(r("@scope/pkg/sub"), Import::Package("@scope/pkg".into()));
        assert_eq!(r("./nope"), Import::Missing("./nope".into()));
        assert_eq!(
            r("../../../etc/passwd"),
            Import::Missing("../../../etc/passwd".into())
        );
    }

    #[test]
    fn lists_own_sources_only() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("node_modules/x")).unwrap();
        for f in [
            "b.ts",
            "a.js",
            "node_modules/x/i.js",
            "types.d.ts",
            "readme.md",
        ] {
            fs::write(dir.path().join(f), "").unwrap();
        }
        assert_eq!(source_files(dir.path()), ["a.js", "b.ts"]);
    }

    #[test]
    fn parses_typescript_and_reads_strings() {
        let f = parse("a.ts", "const x: string = 'hi';".into()).unwrap();
        assert!(!f.root().has_error());
        let mut found = None;
        walk(f.root(), &mut |n| {
            if n.kind() == "string" {
                found = string_value(&f, n);
            }
        });
        assert_eq!(found.as_deref(), Some("hi"));
    }
}
