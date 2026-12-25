#![allow(clippy::unwrap_used)]

use super::*;
use crate::testing::project;

type Row<'a> = (&'a str, &'a str, bool, bool, Option<&'static str>);

fn rows(inventory: &Inventory) -> Vec<Row<'_>> {
    inventory
        .packages
        .iter()
        .map(|p| {
            let d = &p.dependency;
            (
                d.name.as_str(),
                d.version.as_str(),
                d.direct,
                d.dev,
                p.unknown_source,
            )
        })
        .collect()
}

fn left_out(inventory: &Inventory) -> Vec<&str> {
    inventory.unlisted.iter().map(|(n, _)| n.as_str()).collect()
}

#[test]
fn pinned_requirements_are_listed_and_nothing_is_guessed() {
    let dir = project(&[
        (
            "requirements.txt",
            "# web\nFastAPI[standard]==0.115.0  # pinned\nuvicorn>=0.30\n-r requirements/db.txt\n\
             git+https://user:secret@example.com/x.git\ntyping_extensions == 4.12.2 ; python_version >= '3.8' \\\n    --hash=sha256:aa\n\
             mylib @ https://example.com/mylib.tar.gz\n-e ./local\n",
        ),
        (
            "requirements/db.txt",
            "SQLAlchemy==2.0.30\n-r ../requirements.txt\n",
        ),
        ("requirements-dev.txt", "pytest==8.2.0\nfastapi==0.115.0\n"),
    ]);
    let inventory = inventory(dir.path()).unwrap();
    assert_eq!(inventory.lockfile.as_deref(), Some("requirements.txt"));
    assert_eq!(
        rows(&inventory),
        [
            ("fastapi", "0.115.0", true, false, None),
            ("pytest", "8.2.0", true, true, None),
            ("sqlalchemy", "2.0.30", true, false, None),
            ("typing-extensions", "4.12.2", true, false, None),
        ]
    );
    let out = left_out(&inventory);
    for name in [
        "mylib",
        "uvicorn",
        "an editable package",
        "an entry that names no package",
        "indirect packages",
    ] {
        assert!(out.contains(&name), "{name}: {out:?}");
    }
    let said = format!("{:?}", inventory.unlisted);
    assert!(!said.contains("secret"), "{said}");
}

#[test]
fn another_index_means_the_source_is_not_known() {
    let dir = project(&[(
        "requirements.txt",
        "--extra-index-url https://u:pw@pkgs.example.com/simple\nacme==1.0\n",
    )]);
    let inventory = inventory(dir.path()).unwrap();
    assert_eq!(
        rows(&inventory),
        [("acme", "1.0", true, false, Some(PRIVATE))]
    );
    assert!(!format!("{:?}", inventory.unlisted).contains("pw@"));
}

#[test]
fn a_project_without_exact_versions_has_no_list() {
    let dir = project(&[(
        "pyproject.toml",
        "[project]\ndependencies = [\"fastapi>=0.100\", \"jinja2\"]\n",
    )]);
    let inventory = inventory(dir.path()).unwrap();
    assert_eq!(inventory.lockfile, None);
    assert!(inventory.packages.is_empty());
    assert_eq!(left_out(&inventory), ["fastapi", "jinja2"]);
}

#[test]
fn uv_lock_is_read_and_tells_what_is_only_for_development() {
    let lock = r#"
version = 1
[[package]]
name = "app"
version = "0.1.0"
source = { virtual = "." }

[[package]]
name = "fastapi"
version = "0.115.0"
source = { registry = "https://pypi.org/simple" }
dependencies = [{ name = "starlette" }]

[[package]]
name = "starlette"
version = "0.38.0"
source = { registry = "https://pypi.org/simple" }

[[package]]
name = "pytest"
version = "8.0.0"
source = { registry = "https://pypi.org/simple" }

[[package]]
name = "internal"
version = "1.0.0"
source = { registry = "https://pkgs.example.com/simple" }

[[package]]
name = "vendored"
version = "1.0.0"
source = { path = "vendor/x" }
"#;
    let dir = project(&[
        ("uv.lock", lock),
        (
            "pyproject.toml",
            "[project]\ndependencies = [\"fastapi\", \"internal\", \"vendored\"]\n\
             [dependency-groups]\ndev = [\"pytest\"]\n",
        ),
    ]);
    let inventory = inventory(dir.path()).unwrap();
    assert_eq!(inventory.lockfile.as_deref(), Some("uv.lock"));
    assert_eq!(
        rows(&inventory),
        [
            ("fastapi", "0.115.0", true, false, None),
            ("internal", "1.0.0", true, false, Some(NOT_PYPI)),
            ("pytest", "8.0.0", true, true, None),
            ("starlette", "0.38.0", false, false, None),
            ("vendored", "1.0.0", true, false, Some(BY_ADDRESS)),
        ]
    );
}

#[test]
fn poetry_and_pipenv_lockfiles_are_read() {
    let poetry = r#"
[[package]]
name = "Django"
version = "5.0"
groups = ["main"]
[package.dependencies]
fork = "*"

[[package]]
name = "black"
version = "24.0"
groups = ["dev"]

[[package]]
name = "fork"
version = "1.0"
[package.source]
type = "git"
url = "https://example.com/fork.git"
"#;
    let dir = project(&[
        ("poetry.lock", poetry),
        (
            "pyproject.toml",
            "[tool.poetry.dependencies]\npython = \"^3.12\"\ndjango = \"5.0\"\n",
        ),
    ]);
    assert_eq!(
        rows(&inventory(dir.path()).unwrap()),
        [
            ("black", "24.0", false, true, None),
            ("django", "5.0", true, false, None),
            ("fork", "1.0", false, false, Some(BY_ADDRESS)),
        ]
    );

    let dir = project(&[(
        "Pipfile.lock",
        r#"{"_meta":{"sources":[{"url":"https://pypi.org/simple"}]},
            "default":{"flask":{"version":"==3.0.0"},"x":{"git":"https://example.com/x"}},
            "develop":{"pytest":{"version":"==8.0.0"}}}"#,
    )]);
    assert_eq!(
        rows(&inventory(dir.path()).unwrap()),
        [
            ("flask", "3.0.0", false, false, None),
            ("pytest", "8.0.0", false, true, None),
            ("x", "unknown", false, false, Some(BY_ADDRESS)),
        ]
    );
}

#[test]
fn a_broken_lockfile_is_named_and_the_pinned_list_is_used() {
    let dir = project(&[
        ("poetry.lock", "not = [toml"),
        ("requirements.txt", "fastapi==0.1\nstarlette==0.2\n"),
    ]);
    let inventory = inventory(dir.path()).unwrap();
    assert_eq!(
        inventory.unreadable.as_ref().map(|(n, _)| n.as_str()),
        Some("poetry.lock")
    );
    assert_eq!(inventory.packages.len(), 2);
}

#[test]
fn a_poetry_dependency_given_as_a_list_is_as_strict_as_its_strictest_entry() {
    let pyproject = r#"
[tool.poetry.dependencies]
a = [{ version = "1.0", python = "<3.12" }, { git = "https://example.com/a.git" }]
b = [{ version = "1.0" }, { version = "2.0", source = "shop" }]
c = [{ version = "1.0", python = "<3.12" }, { version = "2.0", python = ">=3.12" }]
d = 3
"#;
    let dir = project(&[("pyproject.toml", pyproject)]);
    let declared = super::declared(dir.path(), &[String::new()]);
    let source = |name: &str| declared.packages.get(name).map(|r| r.source);
    assert_eq!(source("a"), Some(Source::Address));
    assert_eq!(source("b"), Some(Source::OtherIndex));
    assert_eq!(source("c"), Some(Source::PyPi));
    assert_ne!(source("d"), Some(Source::PyPi));
}

#[test]
fn a_pip_setting_names_another_index_wherever_it_stands() {
    for (settings, other) in [
        ("[global]\nindex-url = https://pypi.org/simple\n", false),
        (
            "[global]\ntimeout = 60\n# index-url = https://x.invalid/\n",
            false,
        ),
        ("[global]\nindex_url: https://x.invalid/simple\n", true),
        (
            "[global]\nextra-index-url = https://pypi.org/simple https://x.invalid/simple\n",
            true,
        ),
        (
            "[global]\nextra-index-url =\n  https://pypi.org/simple\n  https://x.invalid/?a=b\n",
            true,
        ),
        (
            "[global]\nindex-url = https://pypi.org.x.invalid/simple\n",
            true,
        ),
        ("[install]\nfind-links = ./wheels\n", true),
        ("[global]\n  index-url = https://x.invalid/simple\n", true),
        ("[global]\n--Index_URL = https://x.invalid/simple\n", true),
        ("[global]\npypi-url = https://x.invalid/simple\n", true),
        (
            "[global]\nindex-url = https://pypi.org/simple\ncert = /etc/ca.pem\n",
            false,
        ),
    ] {
        assert_eq!(super::pip_uses_another_index(settings), other, "{settings}");
    }
}

#[test]
fn every_way_to_name_another_index_in_a_requirements_file_counts() {
    for (line, other) in [
        ("--index-url https://pypi.org/simple", false),
        ("-i https://pypi.org/simple/", false),
        ("--only-binary=:all:", false),
        ("--hash=sha256:00", false),
        ("fastapi==1.0", false),
        ("-ihttps://x.invalid/simple", true),
        ("-i\thttps://x.invalid/simple", true),
        ("--pypi-url=https://x.invalid/simple", true),
        ("--extra-index https://x.invalid/simple", true),
        ("--index-url https://pypi.org.x.invalid/simple", true),
        ("-f ./wheels", true),
        (
            "-i https://pypi.org/simple --extra-index-url https://x.invalid/simple",
            true,
        ),
        (
            "--trusted-host x --index-url https://x.invalid/simple",
            true,
        ),
        ("--index-url \"https://pypi.org/simple\" --pre", false),
        ("-r base.txt", false),
        ("--pre --index-url=https://x.invalid/simple", true),
    ] {
        assert_eq!(names_another_index(line), other, "{line}");
    }
    let dir = project(&[
        ("requirements.txt", "-c limits.txt\nacme==1.0\n"),
        (
            "limits.txt",
            "acme==1.0\n--pypi-url https://x.invalid/simple\n",
        ),
    ]);
    let found = inventory(dir.path()).unwrap();
    assert_eq!(found.packages[0].unknown_source, Some(PRIVATE));
}

#[test]
fn uv_settings_count_wherever_they_are() {
    let index = "extra-index-url = [\"https://x.invalid/simple\"]\n";
    let list = "[project]\nname = \"a\"\n";
    for (file, text) in [
        ("uv.toml", index.to_owned()),
        ("uv.toml", format!("[pip]\n{index}")),
        ("pyproject.toml", format!("{list}[tool.uv]\n{index}")),
        ("pyproject.toml", format!("{list}[tool.uv.pip]\n{index}")),
    ] {
        let dir = project(&[("requirements.txt", "acme==1.0\n"), (file, &text)]);
        let found = inventory(dir.path()).unwrap();
        assert_eq!(found.packages[0].unknown_source, Some(PRIVATE), "{text}");
    }
}

#[test]
fn an_included_list_that_is_not_read_could_name_another_index() {
    let unknown = |files: &[(&str, &str)]| {
        let found = inventory(project(files).path()).unwrap();
        found.packages[0].unknown_source.is_some()
    };
    let index = "--index-url https://x.invalid/simple\n";
    let main = |line: &str| format!("acme==1.0\n{line}\n");
    // Followed through both kinds, one inside the other.
    let nested = [
        ("requirements.txt", &*main("-c a.txt")),
        ("a.txt", "-r b.txt\n"),
        ("b.txt", index),
    ];
    assert!(unknown(&nested));
    assert!(!unknown(&[nested[0], nested[1], ("b.txt", "other==1\n")]));
    for line in [
        "-c https://x.invalid/limits.txt",
        "-r ../outside.txt",
        "-r missing.txt",
        "--pre -r missing.txt",
    ] {
        assert!(unknown(&[("requirements.txt", &main(line))]), "{line}");
    }
    // A list in another folder of the same project is read.
    let dir = project(&[
        ("base.txt", "acme==1.0\n"),
        ("backend/requirements.txt", "-r ../base.txt\n"),
    ]);
    let listed = requirements::read(dir.path(), "backend");
    assert_eq!((listed.requirements.len(), listed.other_index), (1, false));
}

#[test]
fn lines_are_split_and_joined_as_pip_does() {
    for (text, expected) in [
        ("a==1 \\\n --hash=x\r\nb", vec!["a==1  --hash=x", "b"]),
        // A comment does not go on in the next line.
        ("# note \\\n-i x", vec![" # note \\", "-i x"]),
        ("a\r-i x\u{c}b", vec!["a", "-i x", "b"]),
        ("--index-\\\nurl x", vec!["--index-url x"]),
        ("a \\", vec!["a "]),
    ] {
        assert_eq!(logical_lines(text), expected, "{text:?}");
    }
    assert!(names_another_index(r"--no-\binary x"));
    assert!(names_another_index("${OPTIONS}"));
}

#[test]
fn a_list_written_by_powershell_is_read_and_one_that_is_no_text_is_not_trusted() {
    let found = |bytes: Vec<u8>| {
        let dir = project(&[("requirements.txt", "")]);
        std::fs::write(dir.path().join("requirements.txt"), bytes).unwrap();
        inventory(dir.path()).unwrap()
    };
    let text = "acme==1.0\r\n";
    let wide = |unit: fn(u16) -> [u8; 2]| -> Vec<u8> {
        let text = format!("\u{feff}{text}");
        text.encode_utf16().flat_map(unit).collect()
    };
    for bytes in [wide(u16::to_le_bytes), wide(u16::to_be_bytes)] {
        let found = found(bytes);
        assert_eq!(rows(&found), [("acme", "1.0", true, false, None)]);
    }
    let latin = [text.as_bytes(), b"# caf\xe9\n"].concat();
    let found = found(latin);
    assert_eq!(rows(&found), [("acme", "1.0", true, false, Some(PRIVATE))]);
}

#[test]
fn a_line_that_only_pip_can_read_makes_the_source_unknown() {
    for (line, unknown) in [
        ("# encoding of the café: none", false),
        ("# -*- coding: utf-8 -*-", false),
        ("# -*- coding: utf-7 -*-", true),
        ("# encoding coding: utf-7", true),
        ("${OPTIONS}", true),
        ("--pre ${OPTIONS}", true),
        ("\u{1f}-i https://x.invalid/simple", true),
    ] {
        let dir = project(&[("requirements.txt", &format!("{line}\nacme==1.0\n"))]);
        let found = inventory(dir.path()).unwrap();
        let source = found.packages[0].unknown_source;
        assert_eq!(source.is_some(), unknown, "{line:?}");
    }
}

#[test]
fn a_long_line_of_encodings_is_read_in_little_time() {
    let text = format!("# {}", "coding:utf-8 ".repeat(400_000));
    let started = std::time::Instant::now();
    assert!(decoded(text.as_bytes()).1);
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
}
