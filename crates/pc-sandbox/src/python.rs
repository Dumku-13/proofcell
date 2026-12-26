//! The image of a FastAPI app. What pip is told to install is written here, never taken
//! over from the project: names, extras, versions and markers that were read and checked
//! one by one. So no option, address or path of a project's list reaches pip.
//!
//! Packages are installed as wheels only, from pypi.org only, so that no code of a package
//! runs during the install.

use crate::docker::{LABEL, PYTHON_IMAGE, SWEEP_LABEL};
use crate::image::{
    Context_, Image, ImageOwner, app_steps, archive, deps_image, hash, read_inside,
};
use anyhow::{Context, Result, bail, ensure};
use pc_core::{BuildPlan, EventSink};
use regex::Regex;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::LazyLock;

/// Why a package without a wheel is not installed.
pub(crate) const NO_WHEEL: &str =
    "pypi.org has no wheel of it that fits, and building it would run its code during the install";
/// Where pip puts the packages: the only place its user can write to. Not on pip's own path.
const PREFIX: &str = "/opt/pc";
/// Who runs pip: neither root nor the app.
const BUILD_USER: &str = "1500:1500";
/// Added to the system's packages after the install, so that the app, and nothing that ran
/// during the install, finds what was installed. `addsitedir` also reads the `.pth` files of
/// the packages themselves, which a plain path would not.
const PTH: &str = "import site; site.addsitedir('/opt/pc/lib/python3.13/site-packages')\n";
/// Marks installed packages that are on the Python image, for the cache's arithmetic.
pub(crate) const FROM_LABEL: &str = "proofcell.from";
/// The app's user, by number: a name would be looked up in a file of the image.
pub(crate) const USER: &str = "1000:1000";
/// Any list of packages larger than this is not read.
const MAX_LIST_BYTES: u64 = 1024 * 1024;
const MAX_LISTS: usize = 20;
const MAX_LINES: usize = 20_000;
const MAX_LOGGED: usize = 30;
/// Never left out: without them there is nothing to start.
const ESSENTIAL: [&str; 2] = ["fastapi", "uvicorn"];
/// What a router module that is left out is replaced by: whatever name is taken from it is
/// an empty router.
pub(crate) const STUB: &str = r#"from fastapi import APIRouter


def __getattr__(name):
    if name.startswith("__"):
        raise AttributeError(name)
    router = globals()[name] = APIRouter()
    return router
"#;
/// `--isolated`: no environment variable and no configuration of a user. `--only-binary`:
/// no package is built, so none of its code runs.
const PIP_INSTALL: &str = "/usr/local/bin/python -I -m pip --isolated install --only-binary :all: \
    --index-url https://pypi.org/simple --no-input --no-cache-dir --disable-pip-version-check \
    --ignore-installed --no-warn-script-location -r requirements.txt -c constraints.txt";

fn rx(pattern: &str) -> Regex {
    // Constant patterns, all built by the tests.
    #[allow(clippy::unwrap_used)]
    Regex::new(pattern).unwrap()
}

/// How pypi.org tells names apart. `None` if it is not a name.
fn package_name(name: &str) -> Option<String> {
    static NAME: LazyLock<Regex> =
        LazyLock::new(|| rx(r"^[A-Za-z0-9](?:[A-Za-z0-9._-]{0,98}[A-Za-z0-9])?$"));
    static RUNS: LazyLock<Regex> = LazyLock::new(|| rx(r"[-_.]+"));
    NAME.is_match(name).then(|| {
        RUNS.replace_all(&name.to_ascii_lowercase(), "-")
            .into_owned()
    })
}

/// `>= 1.0, < 2` without its spaces, or `None` if it is anything but versions.
fn specifier(text: &str) -> Option<String> {
    static CLAUSE: LazyLock<Regex> =
        LazyLock::new(|| rx(r"^(===|==|!=|<=|>=|~=|<|>)\s*([A-Za-z0-9][A-Za-z0-9.*+!_-]{0,59})$"));
    let clauses = text.split(',').map(|clause| {
        let found = CLAUSE.captures(clause.trim())?;
        Some(format!("{}{}", &found[1], &found[2]))
    });
    Some(clauses.collect::<Option<Vec<_>>>()?.join(","))
}

/// A line that names a package from the index.
#[derive(Debug, PartialEq)]
struct Requirement {
    name: String,
    extras: BTreeSet<String>,
    /// Empty if the line names no version.
    versions: String,
    /// Empty if the line has no condition.
    marker: String,
}

#[derive(Debug, PartialEq)]
enum Line {
    Package(Requirement),
    /// Not passed on, with why, and the package it is about if it says so. Never the line
    /// itself: an address can hold a password.
    LeftOut(String, Option<String>),
}

const BY_ADDRESS: &str = "a path, URL or Git repository is not installed";
const NOT_UNDERSTOOD: &str = "not a package name with versions, so it is not installed";

fn read_line(line: &str) -> Option<Line> {
    static COMMENT: LazyLock<Regex> = LazyLock::new(|| rx(r"(^|\s)#.*$"));
    static EGG: LazyLock<Regex> = LazyLock::new(|| rx(r"[#&]egg=([A-Za-z0-9._-]+)"));
    static FLAG: LazyLock<Regex> = LazyLock::new(|| rx(r"^(--[a-z-]{1,30}|-[A-Za-z])"));
    /// Comparisons of what the machine is: no `-`, so nothing in it reads as an option.
    static MARKER: LazyLock<Regex> = LazyLock::new(|| rx(r#"^[A-Za-z0-9 _.<>=!~'",()]{1,300}$"#));

    let egg = EGG.captures(line).and_then(|c| package_name(&c[1]));
    let line = COMMENT.replace(line, "");
    let line = line.trim();
    if line.is_empty() {
        return None;
    }
    if line.starts_with('-') {
        let flag = FLAG.find(line).map_or("an option", |m| m.as_str());
        let why = match flag {
            "-e" | "--editable" => format!("{flag}: an editable install is not done"),
            "--hash" => return None,
            _ => format!("the option {flag} is not passed on to pip"),
        };
        return Some(Line::LeftOut(why, egg));
    }
    // What follows the requirement, such as `--hash=...`, is not ours to pass on.
    let line = line
        .split_once(" -")
        .map_or(line, |(before, _)| before)
        .trim();
    let (line, marker) = match line.split_once(';') {
        Some((line, marker)) => (line.trim(), marker.trim()),
        None => (line, ""),
    };
    let end = line
        .find(|c: char| !(c.is_ascii_alphanumeric() || "-_.".contains(c)))
        .unwrap_or(line.len());
    let (name, mut rest) = (package_name(&line[..end]), line[end..].trim());
    let mut extras = BTreeSet::new();
    if let Some((listed, after)) = rest.strip_prefix('[').and_then(|r| r.split_once(']')) {
        for extra in listed.split(',').map(str::trim).filter(|e| !e.is_empty()) {
            let Some(extra) = package_name(extra) else {
                return Some(Line::LeftOut(NOT_UNDERSTOOD.to_owned(), name));
            };
            extras.insert(extra);
        }
        rest = after.trim();
    }
    if rest.starts_with('@') || line.contains("://") || line.starts_with(['.', '/']) {
        let name = egg.or_else(|| rest.starts_with('@').then_some(name).flatten());
        return Some(Line::LeftOut(BY_ADDRESS.to_owned(), name));
    }
    let Some(name) = name else {
        return Some(Line::LeftOut(NOT_UNDERSTOOD.to_owned(), None));
    };
    let rest = rest.trim_start_matches('(').trim_end_matches(')').trim();
    let versions = if rest.is_empty() {
        Some(String::new())
    } else {
        specifier(rest)
    };
    match versions {
        Some(versions) if marker.is_empty() || MARKER.is_match(marker) => {
            Some(Line::Package(Requirement {
                name,
                extras,
                versions,
                marker: marker.to_owned(),
            }))
        }
        _ => Some(Line::LeftOut(NOT_UNDERSTOOD.to_owned(), None)),
    }
}

/// What the project's lists say.
#[derive(Debug, Default)]
struct Listed {
    /// Every name in them, with its extras.
    packages: BTreeMap<String, BTreeSet<String>>,
    /// Lines for pip's constraints: the versions of the first list that names a package.
    versions: BTreeMap<String, Vec<String>>,
    /// Named with an address: not to be taken from pypi.org in its place.
    by_address: BTreeSet<String>,
    left_out: Vec<String>,
    other_index: bool,
}

impl Listed {
    fn read(&mut self, file: &str, text: &str) {
        let mut here: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let lines = pc_analyzer::pypi::logical_lines(text);
        for (number, line) in lines.iter().take(MAX_LINES).enumerate() {
            match read_line(line) {
                None => {}
                Some(Line::Package(found)) => {
                    if !found.versions.is_empty() {
                        let marker = match found.marker.as_str() {
                            "" => String::new(),
                            marker => format!(" ; {marker}"),
                        };
                        let line = format!("{}{}{marker}", found.name, found.versions);
                        here.entry(found.name.clone()).or_default().push(line);
                    }
                    self.packages
                        .entry(found.name)
                        .or_default()
                        .extend(found.extras);
                }
                Some(Line::LeftOut(why, name)) => {
                    self.other_index |= pc_analyzer::pypi::names_another_index(line);
                    self.left_out
                        .push(format!("{file}, entry {}: {why}", number + 1));
                    self.by_address
                        .extend(name.filter(|_| why == BY_ADDRESS || why.starts_with('-')));
                }
            }
        }
        for (name, lines) in here {
            self.versions.entry(name).or_insert(lines);
        }
    }
}

/// `requirements.txt` first, then the other lists, without those for development.
fn lists(root: &Path) -> Vec<String> {
    let names = |dir: &str| {
        let folder = root.join(dir);
        let plain = folder.symlink_metadata().is_ok_and(|m| m.is_dir());
        let entries = plain.then(|| std::fs::read_dir(folder).ok()).flatten();
        let mut names: Vec<String> = entries
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|name| {
                let name = name.to_ascii_lowercase();
                name.ends_with(".txt")
                    && (!dir.is_empty() || name.starts_with("requirements"))
                    && !name
                        .split(['-', '_', '.'])
                        .any(|word| ["dev", "develop", "test", "tests"].contains(&word))
            })
            .collect();
        names.sort_by_key(|name| (name != "requirements.txt", name.clone()));
        names
    };
    let mut found = names("");
    found.extend(
        names("requirements")
            .into_iter()
            .map(|name| format!("requirements/{name}")),
    );
    found.truncate(MAX_LISTS);
    found
}

fn listed(root: &Path, canonical_root: &Path, sink: &dyn EventSink) -> Listed {
    let mut listed = Listed::default();
    for file in lists(root) {
        let small = root
            .join(&file)
            .symlink_metadata()
            .is_ok_and(|m| m.is_file() && m.len() <= MAX_LIST_BYTES);
        let read = small.then(|| read_inside(root, canonical_root, &file));
        match read {
            Some(Ok(bytes)) => {
                let (text, certain) = pc_analyzer::pypi::decoded(&bytes);
                listed.other_index |= !certain;
                listed.read(&file, &text);
            }
            Some(Err(error)) => sink.log("build", &format!("{file} is not read: {error}")),
            None => sink.log(
                "build",
                &format!("{file} is not read: it is a link or too large"),
            ),
        }
    }
    listed
}

/// The versions of the project's lockfile.
#[derive(Debug, Default)]
struct Lock {
    file: String,
    /// By name, for packages from pypi.org that the lockfile has in one version.
    versions: BTreeMap<String, String>,
}

/// One plain version, and nothing that pip could read as more.
fn is_version(version: &str) -> bool {
    let line = format!("=={version}");
    !version.contains([',', '*']) && specifier(&line).is_some_and(|checked| checked == line)
}

fn lock(root: &Path, sink: &dyn EventSink) -> Lock {
    let inventory = match pc_analyzer::pypi::inventory(root) {
        Ok(inventory) => inventory,
        Err(why) => {
            sink.log("build", &format!("the lockfile is not read: {why}"));
            return Lock::default();
        }
    };
    if let Some((file, why)) = &inventory.unreadable {
        sink.log("build", &format!("{file} is not read: {why}"));
    }
    let locks = pc_analyzer::pypi::LOCKFILES;
    let is_lock = |file: &String| locks.contains(&file.rsplit('/').next().unwrap_or(file));
    let Some(file) = inventory.lockfile.filter(is_lock) else {
        return Lock::default();
    };
    let mut versions = BTreeMap::new();
    let mut several = BTreeSet::new();
    for package in inventory.packages {
        let version = package.dependency.version;
        let Some(name) = package_name(&package.dependency.name) else {
            continue;
        };
        // One for each kind of system: pip would have to be told which.
        if versions.insert(name.clone(), version.clone()).is_some()
            || package.unknown_source.is_some()
            || !is_version(&version)
        {
            several.insert(name);
        }
    }
    versions.retain(|name, _| !several.contains(name));
    Lock { file, versions }
}

/// What a build gives up, one thing at a time, when pip cannot install what the project asks for.
#[derive(Debug, Default)]
pub(crate) struct Concessions {
    /// Not installed: there is no wheel.
    without: BTreeSet<String>,
    /// Installed in another version than the locked one, which has no wheel.
    unlocked: BTreeSet<String>,
    /// Why the lockfile is not followed at all.
    lock_left: Option<String>,
}

/// How many packages without a wheel are left out, or unlocked, before that is given up.
const MAX_WITHOUT_WHEEL: usize = 5;

impl Concessions {
    /// What to do differently after `error`, to be logged; `None` if nothing would help.
    /// `locked` and `optional` are those of the image that failed.
    pub fn after(
        &mut self,
        error: &str,
        locked: &BTreeSet<String>,
        optional: &[String],
    ) -> Option<String> {
        let name = match without_wheel(error) {
            Some(name) => name,
            None if !locked.is_empty() && conflicting(error) => {
                return Some(self.leave_lock("its versions do not fit together here"));
            }
            None => return None,
        };
        if locked.contains(&name) && self.unlocked.len() < MAX_WITHOUT_WHEEL {
            let said = format!(
                "{name} is taken in another version than the locked one, which has no wheel that fits"
            );
            self.unlocked.insert(name);
            return Some(said);
        }
        if !locked.contains(&name)
            && optional.contains(&name)
            && self.without.len() < MAX_WITHOUT_WHEEL
        {
            let said = format!(
                "{name} is not installed: pypi.org has no wheel of it that fits, and building \
                 it would run its code during the install"
            );
            self.without.insert(name);
            return Some(said);
        }
        (!locked.is_empty()).then(|| self.leave_lock(&format!("{name} has no wheel that fits")))
    }

    fn leave_lock(&mut self, why: &str) -> String {
        self.unlocked.clear();
        self.lock_left = Some(why.to_owned());
        format!("the lockfile is not followed: {why}")
    }

    /// What the result has to say about versions. `lock` is the project's, as written.
    fn notes(&self, lock: &Lock) -> Vec<String> {
        if let Some(why) = &self.lock_left {
            return vec![format!(
                "package versions: NOT THOSE OF {}: {why}. pip took the newest that fit",
                lock.file
            )];
        }
        let unlocked = self.unlocked.iter().filter_map(|name| {
            let version = lock.versions.get(name)?;
            Some(format!(
                "{name}: ANOTHER VERSION than the {version} of {}, which has no wheel for the \
                 sandbox's Python 3.13",
                lock.file
            ))
        });
        unlocked.collect()
    }
}

/// Whether pip gave up because the versions asked for exclude each other.
fn conflicting(error: &str) -> bool {
    error.contains("ResolutionImpossible") || error.contains("conflicting dependencies")
}

/// What pip is given.
#[derive(Debug, Default)]
struct Install {
    requirements: String,
    constraints: String,
    /// May be left out if there is no wheel.
    optional: Vec<String>,
    /// Not installed, with why.
    missing: BTreeMap<String, String>,
    unpinned: Vec<String>,
}

/// `locked` goes before the versions of the lists.
fn install(
    listed: &Listed,
    locked: &BTreeMap<String, String>,
    packages: &[String],
    without: &BTreeSet<String>,
    sink: &dyn EventSink,
) -> Install {
    let mut install = Install::default();
    let mut wanted = BTreeSet::from(["uvicorn".to_owned()]);
    for package in packages {
        match package_name(package) {
            Some(name) => {
                wanted.insert(name);
            }
            // Not repeated: it could be an address with a password in it.
            None => sink.log(
                "build",
                "refused an entry of the plan, which is not the name of a package",
            ),
        }
    }
    for name in wanted {
        if listed.by_address.contains(&name) {
            sink.log(
                "build",
                &format!("refused {name}, which is not installed: {BY_ADDRESS}"),
            );
            continue;
        }
        if without.contains(&name) {
            install.missing.insert(name, NO_WHEEL.to_owned());
            continue;
        }
        let extras = listed.packages.get(&name).into_iter().flatten();
        let extras: Vec<&str> = extras.map(String::as_str).collect();
        let extras = match extras.is_empty() {
            true => String::new(),
            false => format!("[{}]", extras.join(",")),
        };
        install.requirements += &format!("{name}{extras}\n");
        if !listed.versions.contains_key(&name) && !locked.contains_key(&name) {
            install.unpinned.push(name.clone());
        }
        if !ESSENTIAL.contains(&name.as_str()) {
            install.optional.push(name);
        }
    }
    // Also those the plan already leaves out: the app may run without them, differently.
    for name in &listed.by_address {
        install.missing.insert(name.clone(), BY_ADDRESS.to_owned());
    }
    let pinned = locked.iter().map(|(name, version)| {
        let line = format!("{name}=={version}");
        (name, vec![line])
    });
    let mut versions = listed.versions.clone();
    versions.extend(pinned.map(|(name, lines)| (name.clone(), lines)));
    for (name, lines) in &versions {
        if !without.contains(name) && !listed.by_address.contains(name) {
            for line in lines {
                install.constraints += line;
                install.constraints.push('\n');
            }
        }
    }
    install
}

/// The folder that module names start from, as `--app-dir` takes it, after checking that
/// `asgi` is `module:variable` and nothing that uvicorn would read as an option.
pub(crate) fn app_dir(entry: &str, asgi: &str) -> Result<String> {
    static ASGI: LazyLock<Regex> = LazyLock::new(|| rx(r"^[^\W\d]\w*(\.[^\W\d]\w*)*:[^\W\d]\w*$"));
    ensure!(
        ASGI.is_match(asgi),
        "{asgi:?} is not an app as `package.module:variable`"
    );
    let module = asgi.split(':').next().unwrap_or_default().replace('.', "/");
    for file in [format!("{module}.py"), format!("{module}/__init__.py")] {
        if entry == file {
            return Ok("/app".to_owned());
        }
        if let Some(base) = entry.strip_suffix(&format!("/{file}")) {
            return Ok(format!("/app/{base}"));
        }
    }
    bail!("{entry} is not the module of {asgi}")
}

/// The package pip found no wheel of, if that is why the build failed. A build that could
/// not reach the index says the same, and is not taken for this.
pub(crate) fn without_wheel(error: &str) -> Option<String> {
    // The second form is what pip says when a constraint pins the version.
    static NONE: LazyLock<Regex> = LazyLock::new(|| {
        rx(
            r"(?:No matching distribution found for |no matching distributions available for your environment:\s+)([A-Za-z0-9._-]+)",
        )
    });
    let offline = ["Retrying (", "NewConnectionError", "name resolution"];
    if offline.iter().any(|sign| error.contains(sign)) {
        return None;
    }
    package_name(&NONE.captures(error)?[1])
}

/// What a FastAPI app's image is made of. `entries` holds the project's files.
#[allow(clippy::too_many_arguments)]
pub(crate) fn context(
    root: &Path,
    canonical_root: &Path,
    plan: &BuildPlan,
    entries: BTreeMap<String, Vec<u8>>,
    placeholders: Vec<String>,
    owner: ImageOwner<'_>,
    base_id: &str,
    given_up: &Concessions,
    sink: &dyn EventSink,
) -> Result<Context_> {
    let asgi = plan.asgi.as_deref().context("the plan names no app")?;
    app_dir(&plan.entry, asgi)?;
    let listed = listed(root, canonical_root, sink);
    for line in listed.left_out.iter().take(MAX_LOGGED) {
        sink.log("build", line);
    }
    if listed.other_index {
        sink.log(
            "build",
            "warning: the project names another package index; names are looked up on \
             pypi.org only",
        );
    }
    let lock = lock(root, sink);
    let mut locked = lock.versions.clone();
    locked.retain(|name, _| given_up.lock_left.is_none() && !given_up.unlocked.contains(name));
    if !locked.is_empty() {
        sink.log("build", &format!("package versions as in {}", lock.file));
    }
    let mut install = install(&listed, &locked, &plan.packages, &given_up.without, sink);
    for (name, why) in &plan.not_installed {
        let why = why.strip_prefix("not installed: ").unwrap_or(why);
        let known = install.missing.entry(name.clone());
        known.or_insert_with(|| why.to_owned());
    }
    let in_project_file = || {
        let file = read_inside(root, canonical_root, "pyproject.toml");
        file.is_ok_and(|bytes| String::from_utf8_lossy(&bytes).contains("uvicorn"))
    };
    if !listed.packages.contains_key("uvicorn") && !in_project_file() {
        sink.log(
            "build",
            "added uvicorn, which serves the app: the project does not list it",
        );
    }
    if !install.unpinned.is_empty() {
        sink.log(
            "build",
            &format!(
                "warning: no version in the project's lockfile or requirements files is used for \
                 {}, so pip takes the newest that fits",
                install.unpinned.join(", ")
            ),
        );
    }

    let installed = BTreeMap::from([
        ("pc-site/pc_deps.pth".to_owned(), PTH.as_bytes().to_vec()),
        (
            "deps/requirements.txt".to_owned(),
            install.requirements.into_bytes(),
        ),
        (
            "deps/constraints.txt".to_owned(),
            install.constraints.into_bytes(),
        ),
    ]);
    let head = [
        format!("FROM {PYTHON_IMAGE}"),
        format!("LABEL {LABEL}=1 {SWEEP_LABEL}=1 {FROM_LABEL}=python proofcell.base={base_id}"),
    ];
    let steps = [
        format!(
            "RUN /usr/sbin/useradd --uid 1000 --no-create-home --home-dir /tmp --shell /usr/sbin/nologin \
             app && /usr/sbin/useradd --uid 1500 --no-create-home --home-dir /tmp --shell /usr/sbin/nologin \
             build && /bin/mkdir {PREFIX} && /bin/chown build: {PREFIX}"
        ),
        "WORKDIR /pc-deps".to_owned(),
        "COPY deps/ ./".to_owned(),
        format!("USER {BUILD_USER}"),
        format!("RUN {PIP_INSTALL} --prefix {PREFIX}"),
        // Nothing of Python runs after this.
        "USER 0:0".to_owned(),
        "COPY pc-site/ /usr/local/lib/python3.13/site-packages/".to_owned(),
        // Behind the system's folders: no package can stand in for a program of the system.
        format!("ENV PATH=$PATH:{PREFIX}/bin"),
        "WORKDIR /app".to_owned(),
        "WORKDIR /srv".to_owned(),
    ];
    let deps: Image = deps_image(&installed, &head, &steps)?;
    let lines = vec![format!("FROM {}", deps.tag), "COPY app/ ./".to_owned()];
    let tar = archive(&entries, &app_steps(lines, USER, owner))?;
    Ok(Context_ {
        app: Image {
            tag: format!("proofcell-app:{}", hash(&tar)),
            tar,
        },
        deps: Some(deps),
        typescript: false,
        stand_ins: Vec::new(),
        scripted: Vec::new(),
        placeholders,
        optional: install.optional,
        missing: install.missing.into_iter().collect(),
        locked: locked.into_keys().collect(),
        notes: given_up.notes(&lock),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use pc_core::MemorySink;

    fn listed(text: &str) -> Listed {
        let mut listed = Listed::default();
        listed.read("requirements.txt", text);
        listed
    }

    #[test]
    fn pinned_versions_extras_and_markers_are_kept() {
        let found = listed(
            "Flask_Thing[b, a] == 1.2.3  # why\nuvloop==0.1 ; sys_platform != 'win32'\n\
             h11 >= 0.1, < 2\nidna==3.0 \\\n    --hash=sha256:abc\nanyio\n",
        );
        let lines: Vec<&String> = found.versions.values().flatten().collect();
        assert_eq!(
            lines,
            [
                "flask-thing==1.2.3",
                "h11>=0.1,<2",
                "idna==3.0",
                "uvloop==0.1 ; sys_platform != 'win32'"
            ]
        );
        assert_eq!(found.packages["flask-thing"].len(), 2);
        assert!(found.packages.contains_key("anyio"));
        assert!(found.left_out.is_empty(), "{:?}", found.left_out);
    }

    const HOSTILE: &str = "--extra-index-url https://me:hunter2@evil.example/simple\n\
        -i https://evil.example/simple\n--find-links=https://evil.example/\n\
        --trusted-host evil.example\ngit+https://me:hunter2@evil.example/x.git#egg=gitpkg\n\
        urlpkg @ https://evil.example/urlpkg.whl\n-e .\n-revil.txt\n-evil==1\n./local.whl\n\
        inject==1 --install-option=--evil\nmarker==1 ; python_version > '3' --global-option x\n\
        bad==1;python_version=='-x'\nworse==1 https://evil.example\nfastapi==1.0\n";

    #[test]
    fn no_option_address_or_path_reaches_pip() {
        let found = listed(HOSTILE);
        let sink = MemorySink::default();
        let plan = [
            "fastapi",
            "gitpkg",
            "urlpkg",
            "--index-url=http://evil.example",
            "-evil",
            "ok @ https://evil.example",
        ];
        let plan = plan.map(str::to_owned);
        let given = install(&found, &BTreeMap::new(), &plan, &BTreeSet::new(), &sink);
        assert_eq!(given.requirements, "fastapi\nuvicorn\n");
        assert_eq!(
            given.constraints,
            "fastapi==1.0\ninject==1\nmarker==1 ; python_version > '3'\n"
        );
        assert!(given.missing.keys().eq(["gitpkg", "urlpkg"]));
        assert!(found.other_index);
        let said = format!("{:?} {:?}", found.left_out, sink.events());
        assert!(!said.contains("hunter2"), "{said}");
    }

    #[test]
    fn a_package_without_a_wheel_can_be_left_out() {
        let found = listed("docopt==0.6.2\nfastapi==1.0\n");
        let plan = ["docopt".to_owned(), "fastapi".to_owned()];
        let without = BTreeSet::from(["docopt".to_owned()]);
        let given = install(
            &found,
            &BTreeMap::new(),
            &plan,
            &without,
            &MemorySink::default(),
        );
        assert_eq!(given.requirements, "fastapi\nuvicorn\n");
        assert_eq!(given.constraints, "fastapi==1.0\n");
        assert!(given.missing.keys().eq(["docopt"]));
        assert!(given.optional.is_empty());

        let said = "ERROR: No matching distribution found for Doc_Opt==0.6.2";
        assert_eq!(without_wheel(said).as_deref(), Some("doc-opt"));
        let pinned = "Additionally, some packages in these conflicts have no matching \
            distributions available for your environment:\n    docopt\nTo fix this";
        assert_eq!(without_wheel(pinned).as_deref(), Some("docopt"));
        assert_eq!(
            without_wheel(&format!("WARNING: Retrying (x)\n{said}")),
            None
        );
        assert_eq!(without_wheel("ERROR: ResolutionImpossible"), None);
    }

    const UV_LOCK: &str = r#"
version = 1
[[package]]
name = "app"
version = "0.1.0"
source = { virtual = "." }
dependencies = [{ name = "fastapi" }, { name = "numpy" }, { name = "ours" }]
[[package]]
name = "fastapi"
version = "0.110.0"
source = { registry = "https://pypi.org/simple" }
[[package]]
name = "numpy"
version = "1.26.0"
source = { registry = "https://pypi.org/simple" }
[[package]]
name = "numpy"
version = "2.0.0"
source = { registry = "https://pypi.org/simple" }
[[package]]
name = "ours"
version = "1.0"
source = { registry = "https://pypi.example/simple" }
[[package]]
name = "starlette"
version = "0.36.3"
source = { registry = "https://pypi.org/simple" }
"#;

    #[test]
    fn the_versions_of_a_lockfile_go_before_those_of_a_list() {
        let dir = tempfile::tempdir().unwrap();
        let write = |name: &str, text: &str| std::fs::write(dir.path().join(name), text).unwrap();
        write("uv.lock", UV_LOCK);
        write(
            "pyproject.toml",
            "[project]\nname = \"app\"\ndependencies = [\"fastapi\", \"numpy\", \"ours\"]\n",
        );
        let sink = MemorySink::default();
        let lock = lock(dir.path(), &sink);
        assert_eq!(lock.file, "uv.lock");
        // Two versions of numpy: pip would have to be told which. `ours` is not from pypi.org.
        assert!(lock.versions.keys().eq(["fastapi", "starlette"]));

        let given = install(
            &listed("fastapi>=0.90\nh11==0.14.0\n"),
            &lock.versions,
            &["fastapi".to_owned()],
            &BTreeSet::new(),
            &sink,
        );
        assert_eq!(
            given.constraints,
            "fastapi==0.110.0\nh11==0.14.0\nstarlette==0.36.3\n"
        );
        assert_eq!(given.unpinned, ["uvicorn"]);

        // A list alone is no lockfile, and is read as before.
        std::fs::remove_file(dir.path().join("uv.lock")).unwrap();
        write("requirements.txt", "fastapi==0.110.0\n");
        assert!(super::lock(dir.path(), &sink).versions.is_empty());
    }

    #[test]
    fn only_a_plain_version_of_a_lockfile_reaches_pip() {
        for version in ["1.0", "2.0.0rc1", "1!2.0", "2.1.0+cpu", "2024.10.4"] {
            assert!(is_version(version), "{version}");
        }
        for version in [
            "",
            "1.*",
            "1,>=0",
            "1\n",
            " 1",
            "1, \n>=2",
            "1\n--index-url https://evil.example",
            "1 ; python_version > '3'",
            "1 @ https://evil.example/x.whl",
        ] {
            assert!(!is_version(version), "{version:?}");
        }
    }

    #[test]
    fn a_locked_version_that_cannot_be_installed_is_given_up_before_the_package_and_said() {
        let lock = Lock {
            file: "uv.lock".to_owned(),
            versions: BTreeMap::from([
                ("docopt".to_owned(), "0.6.2".to_owned()),
                ("pydantic-core".to_owned(), "2.10.1".to_owned()),
            ]),
        };
        let all: BTreeSet<String> = lock.versions.keys().cloned().collect();
        let optional = ["docopt".to_owned()];
        let no = |name: &str| format!("ERROR: No matching distribution found for {name}==1");
        let mut given_up = Concessions::default();
        assert!(given_up.notes(&lock).is_empty());

        // First another version of the package, then no package.
        assert!(given_up.after(&no("docopt"), &all, &optional).is_some());
        let notes = given_up.notes(&lock);
        assert!(notes[0].starts_with("docopt: ANOTHER VERSION than the 0.6.2 of uv.lock"));
        let locked = BTreeSet::from(["pydantic-core".to_owned()]);
        assert!(given_up.after(&no("docopt"), &locked, &optional).is_some());
        assert!(given_up.without.contains("docopt"));

        // The rest does not fit without the locked version: none of them is used.
        assert!(
            given_up
                .after(&no("pydantic_core"), &locked, &optional)
                .is_some()
        );
        let conflict = "ERROR: ResolutionImpossible: for help visit https://pip.pypa.io";
        let locked = BTreeSet::from(["fastapi".to_owned()]);
        assert!(given_up.after(conflict, &locked, &optional).is_some());
        let notes = given_up.notes(&lock);
        assert_eq!(notes.len(), 1);
        assert!(notes[0].contains("NOT THOSE OF uv.lock"), "{notes:?}");

        // Nothing is left to give up, and a build that failed for another reason stays failed.
        let none = BTreeSet::new();
        assert_eq!(given_up.after(conflict, &none, &optional), None);
        assert_eq!(given_up.after(&no("fastapi"), &none, &optional), None);
        assert_eq!(
            Concessions::default().after("ERROR: out of memory", &all, &optional),
            None
        );
        let offline = format!("WARNING: Retrying (x)\n{}", no("docopt"));
        assert_eq!(
            Concessions::default().after(&offline, &all, &optional),
            None
        );
    }

    #[test]
    fn every_package_that_is_not_installed_is_reported_with_why() {
        let dir = tempfile::tempdir().unwrap();
        let lists = "docopt==0.6.2\nhidden @ https://x.invalid/h.whl\nfastapi==1.0\n";
        std::fs::write(dir.path().join("requirements.txt"), lists).unwrap();
        let plan = BuildPlan {
            stack: pc_core::Stack::Fastapi,
            entry: "main.py".to_owned(),
            asgi: Some("main:app".to_owned()),
            files: Vec::new(),
            excluded: 0,
            stub_modules: Vec::new(),
            placeholders: Vec::new(),
            // `hidden` is not in the plan: the analyzer already left it out.
            packages: vec!["docopt".to_owned(), "fastapi".to_owned()],
            not_installed: BTreeMap::from([(
                "ourlib".to_owned(),
                "not installed: from another index".to_owned(),
            )]),
            env: BTreeMap::new(),
            services: Vec::new(),
        };
        let owner = ImageOwner {
            instance: "i",
            project: "p",
        };
        let root = dir.path().canonicalize().unwrap();
        let built = context(
            dir.path(),
            &root,
            &plan,
            BTreeMap::new(),
            Vec::new(),
            owner,
            "base",
            &Concessions {
                without: BTreeSet::from(["docopt".to_owned()]),
                ..Concessions::default()
            },
            &MemorySink::default(),
        )
        .unwrap();
        assert_eq!(
            built.missing,
            [
                ("docopt".to_owned(), NO_WHEEL.to_owned()),
                ("hidden".to_owned(), BY_ADDRESS.to_owned()),
                ("ourlib".to_owned(), "from another index".to_owned()),
            ]
        );
    }

    #[test]
    fn the_app_is_named_as_uvicorn_takes_it() {
        assert_eq!(app_dir("app/main.py", "app.main:app").unwrap(), "/app");
        assert_eq!(
            app_dir("src/pkg/__init__.py", "pkg:api").unwrap(),
            "/app/src"
        );
        for bad in [
            "--reload",
            "-a:b",
            "app.main",
            "app.main:app --reload",
            "a/b:c",
        ] {
            assert!(app_dir("app/main.py", bad).is_err(), "{bad}");
        }
        assert!(app_dir("app/main.py", "other:app").is_err());
    }
}
