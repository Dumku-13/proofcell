//! Where an `import` leads: a file of the project, a folder of it, or something outside.
//!
//! Python looks imports up in a list of folders. Which ones a project runs with cannot be
//! known for sure, so the usual ones are tried: the project's root, `src/`, and the
//! folders above the importing file.

use std::collections::{BTreeSet, HashMap};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Target {
    /// A module of the project, by index into the files.
    File(usize),
    /// A folder without `__init__.py`: a namespace package.
    Folder(String),
    /// Not in the project: the dotted name as written.
    External(String),
    /// Relative, but nothing is there.
    Missing(String),
}

pub(crate) struct Modules {
    /// The file paths, in the order of the files.
    pub paths: Vec<String>,
    by_path: HashMap<String, usize>,
    folders: BTreeSet<String>,
}

fn join(base: &str, rest: &str) -> String {
    match (base.is_empty(), rest.is_empty()) {
        (true, _) => rest.to_owned(),
        (_, true) => base.to_owned(),
        _ => format!("{base}/{rest}"),
    }
}

pub(crate) fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

impl Modules {
    pub fn new(paths: Vec<String>) -> Self {
        let by_path = paths
            .iter()
            .enumerate()
            .map(|(id, p)| (p.clone(), id))
            .collect();
        let mut folders = BTreeSet::new();
        for path in &paths {
            let mut dir = parent(path);
            while !dir.is_empty() && folders.insert(dir.to_owned()) {
                dir = parent(dir);
            }
        }
        Self {
            paths,
            by_path,
            folders,
        }
    }

    pub fn id_of(&self, path: &str) -> Option<usize> {
        self.by_path.get(path).copied()
    }

    /// The module or package at `path`, which has no `.py`.
    fn at(&self, path: &str) -> Option<Target> {
        if let Some(id) = self.id_of(&join(path, "__init__.py")) {
            return Some(Target::File(id));
        }
        if let Some(id) = self.id_of(&format!("{path}.py")) {
            return Some(Target::File(id));
        }
        self.folders
            .contains(path)
            .then(|| Target::Folder(path.to_owned()))
    }

    /// The folders an absolute import of `from` is looked up in, the likeliest first.
    fn bases<'a>(&'a self, from: &'a str) -> Vec<&'a str> {
        let mut bases = vec!["", "src"];
        let mut dir = parent(from);
        while !dir.is_empty() {
            // Inside a package, Python finds a plain name on the path, not next door.
            if !self.by_path.contains_key(&join(dir, "__init__.py")) {
                bases.push(dir);
            }
            dir = parent(dir);
        }
        bases.dedup();
        bases
    }

    /// `import a.b.c`, written in `from`. Also says which folder it was found from.
    pub fn absolute(&self, from: &str, dotted: &str) -> (Target, Option<String>) {
        let path = dotted.replace('.', "/");
        let first = dotted.split('.').next().unwrap_or_default();
        for base in self.bases(from) {
            // The first part decides where it is looked for, as in Python.
            if self.at(&join(base, first)).is_some() {
                let found = self.at(&join(base, &path));
                return match found {
                    Some(target) => (target, Some(base.to_owned())),
                    None => (Target::External(dotted.to_owned()), None),
                };
            }
        }
        (Target::External(dotted.to_owned()), None)
    }

    /// `from ..a.b import ...` with two dots and `a.b`, written in `from`.
    pub fn relative(&self, from: &str, level: usize, dotted: &str) -> Target {
        let mut dir = parent(from);
        for _ in 1..level {
            if dir.is_empty() {
                return Target::Missing(format!("{}{dotted}", ".".repeat(level)));
            }
            dir = parent(dir);
        }
        let path = join(dir, &dotted.replace('.', "/"));
        let found = if path.is_empty() {
            self.id_of("__init__.py").map(Target::File)
        } else {
            self.at(&path)
        };
        found
            .or_else(|| dotted.is_empty().then(|| Target::Folder(dir.to_owned())))
            .unwrap_or_else(|| Target::Missing(format!("{}{dotted}", ".".repeat(level))))
    }

    /// A submodule of a package or folder.
    pub fn member(&self, folder: &str, name: &str) -> Option<Target> {
        self.at(&join(folder, name))
    }

    /// The `__init__.py` files that run before the module at `path` does.
    pub fn packages_of(&self, path: &str) -> Vec<usize> {
        let mut found = Vec::new();
        let mut dir = parent(path);
        while !dir.is_empty() {
            found.extend(self.id_of(&join(dir, "__init__.py")));
            dir = parent(dir);
        }
        found.extend(self.id_of("__init__.py"));
        found
    }
}

/// `app/main.py` seen from the folder `""` is `app.main`; `__init__.py` names its folder.
/// `None` if it cannot be imported by name from there.
pub(crate) fn dotted_name(path: &str, base: &str) -> Option<String> {
    let inside = match base {
        "" => path,
        _ => path.strip_prefix(base)?.strip_prefix('/')?,
    };
    let inside = inside.strip_suffix(".py")?;
    let inside = inside.strip_suffix("/__init__").unwrap_or(inside);
    let parts: Vec<&str> = inside.split('/').collect();
    let named = |p: &&str| {
        !p.is_empty()
            && !p.starts_with(|c: char| c.is_ascii_digit())
            && p.chars().all(|c| c.is_alphanumeric() || c == '_')
    };
    parts.iter().all(named).then(|| parts.join("."))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn modules(paths: &[&str]) -> Modules {
        Modules::new(paths.iter().map(|p| (*p).to_owned()).collect())
    }

    #[test]
    fn imports_are_looked_up_like_python_does() {
        let m = modules(&[
            "app/__init__.py",
            "app/main.py",
            "app/api/users.py",
            "src/pkg/__init__.py",
            "src/pkg/db.py",
            "backend/core/config.py",
            "backend/run.py",
        ]);
        assert_eq!(
            m.absolute("app/main.py", "app.api.users").0,
            Target::File(2)
        );
        assert_eq!(
            m.absolute("app/main.py", "app.api").0,
            Target::Folder("app/api".to_owned())
        );
        let (found, base) = m.absolute("src/pkg/__init__.py", "pkg.db");
        assert_eq!((found, base.as_deref()), (Target::File(4), Some("src")));
        let (found, base) = m.absolute("backend/run.py", "core.config");
        assert_eq!((found, base.as_deref()), (Target::File(5), Some("backend")));
        assert_eq!(
            m.absolute("app/main.py", "fastapi.security").0,
            Target::External("fastapi.security".to_owned())
        );
        // A package of the project whose submodule is not there is not an outside package.
        assert_eq!(
            m.absolute("app/main.py", "app.nope").0,
            Target::External("app.nope".to_owned())
        );
        assert_eq!(m.relative("app/api/users.py", 2, "main"), Target::File(1));
        assert_eq!(m.relative("app/main.py", 1, ""), Target::File(0));
        assert_eq!(
            m.relative("app/main.py", 1, "nope"),
            Target::Missing(".nope".to_owned())
        );
        assert_eq!(
            dotted_name("src/pkg/db.py", "src").as_deref(),
            Some("pkg.db")
        );
        assert_eq!(dotted_name("app/__init__.py", "").as_deref(), Some("app"));
        assert_eq!(dotted_name("my-app/main.py", ""), None);
    }
}
