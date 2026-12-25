//! From what is imported to what has to be installed, by the name it has on pypi.org.

use crate::pypi::{Declared, Source, normalized};
use std::collections::{BTreeMap, BTreeSet};

/// The top names of the standard library (`sys.stdlib_module_names`).
const STDLIB: &str = "abc aifc argparse array ast asynchat asyncio asyncore atexit audioop \
base64 bdb binascii binhex bisect builtins bz2 calendar cgi cgitb chunk cmath cmd code codecs \
codeop collections colorsys compileall concurrent configparser contextlib contextvars copy \
copyreg cProfile crypt csv ctypes curses dataclasses datetime dbm decimal difflib dis \
distutils doctest email encodings ensurepip enum errno faulthandler fcntl filecmp fileinput \
fnmatch fractions ftplib functools gc getopt getpass gettext glob graphlib grp gzip hashlib \
heapq hmac html http idlelib imaplib imghdr imp importlib inspect io ipaddress itertools json \
keyword lib2to3 linecache locale logging lzma mailbox mailcap marshal math mimetypes mmap \
modulefinder msilib msvcrt multiprocessing netrc nis nntplib numbers operator optparse os \
ossaudiodev pathlib pdb pickle pickletools pipes pkgutil platform plistlib poplib posix \
posixpath pprint profile pstats pty pwd py_compile pyclbr pydoc queue quopri random re \
readline reprlib resource rlcompleter runpy sched secrets select selectors shelve shlex \
shutil signal site smtpd smtplib sndhdr socket socketserver spwd sqlite3 sre_compile \
sre_constants sre_parse ssl stat statistics string stringprep struct subprocess sunau \
symtable sys sysconfig syslog tabnanny tarfile telnetlib tempfile termios test textwrap \
threading time timeit tkinter token tokenize tomllib trace traceback tracemalloc tty turtle \
turtledemo types typing unicodedata unittest urllib uu uuid venv warnings wave weakref \
webbrowser winreg winsound wsgiref xdrlib xml xmlrpc zipapp zipfile zipimport zlib zoneinfo \
__future__ _thread";

/// Import names that are not the name of the package. The first candidate that the project
/// declares is taken, otherwise the first.
const NAMES: [(&str, &[&str]); 33] = [
    ("jwt", &["PyJWT"]),
    ("jose", &["python-jose"]),
    ("yaml", &["PyYAML"]),
    ("PIL", &["Pillow"]),
    ("cv2", &["opencv-python-headless", "opencv-python"]),
    ("sklearn", &["scikit-learn"]),
    ("bs4", &["beautifulsoup4"]),
    ("dotenv", &["python-dotenv"]),
    ("multipart", &["python-multipart"]),
    ("bson", &["pymongo"]),
    ("Crypto", &["pycryptodome", "pycryptodomex"]),
    ("dateutil", &["python-dateutil"]),
    ("magic", &["python-magic"]),
    ("OpenSSL", &["pyOpenSSL"]),
    ("psycopg2", &["psycopg2-binary", "psycopg2"]),
    ("MySQLdb", &["mysqlclient"]),
    ("mysql", &["mysql-connector-python"]),
    ("pydantic_settings", &["pydantic-settings"]),
    ("email_validator", &["email-validator"]),
    ("decouple", &["python-decouple"]),
    ("argon2", &["argon2-cffi"]),
    ("jinja2", &["Jinja2"]),
    ("markupsafe", &["MarkupSafe"]),
    ("sqlalchemy", &["SQLAlchemy"]),
    ("fastapi_users", &["fastapi-users"]),
    ("starlette", &["fastapi", "starlette"]),
    ("slugify", &["python-slugify"]),
    ("docx", &["python-docx"]),
    ("telegram", &["python-telegram-bot"]),
    ("socketio", &["python-socketio"]),
    ("jwcrypto", &["jwcrypto"]),
    ("attr", &["attrs"]),
    ("ldap", &["python-ldap"]),
];

/// Modules of a shared namespace and the package each is in.
const SUBPACKAGES: [(&str, &str); 6] = [
    ("google.generativeai", "google-generativeai"),
    ("google.genai", "google-genai"),
    ("google.cloud.storage", "google-cloud-storage"),
    ("google.auth", "google-auth"),
    ("google.oauth2", "google-auth"),
    ("google.protobuf", "protobuf"),
];

/// Packages that a library loads by name, so that nothing imports them.
const DRIVERS: [&str; 9] = [
    "psycopg2-binary",
    "psycopg2",
    "psycopg",
    "psycopg-binary",
    "asyncpg",
    "pymysql",
    "aiomysql",
    "mysqlclient",
    "aiosqlite",
];
const LOADS_DRIVERS: [&str; 5] = [
    "sqlalchemy",
    "sqlmodel",
    "databases",
    "tortoise-orm",
    "piccolo",
];
/// Loaded by name by the library on the left.
const COMPANIONS: [(&str, &[&str]); 4] = [
    ("passlib", &["bcrypt", "argon2-cffi"]),
    ("python-jose", &["cryptography"]),
    ("pyjwt", &["cryptography"]),
    ("sqlalchemy", &["greenlet"]),
];

pub(crate) fn is_stdlib(top: &str) -> bool {
    STDLIB.split_ascii_whitespace().any(|name| name == top)
}

/// The package that an import of `dotted` comes from.
pub(crate) fn package_of(dotted: &str, declared: &Declared) -> Option<String> {
    let top = dotted.split('.').next().unwrap_or(dotted);
    if top.is_empty() || is_stdlib(top) {
        return None;
    }
    let has = |name: &str| declared.packages.contains_key(&normalized(name));
    if let Some((_, package)) = SUBPACKAGES.iter().find(|(module, _)| {
        dotted
            .strip_prefix(module)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
    }) {
        return Some((*package).to_owned());
    }
    // `google` alone says nothing; what follows it names the package.
    if top == "google" {
        let below = dotted.strip_prefix("google.")?;
        let mut parts = below.split('.');
        return match (parts.next()?, parts.next()) {
            ("cloud", part) => Some(normalized(&format!("google-cloud-{}", part?))),
            (part, _) => Some(normalized(&format!("google-{part}"))),
        };
    }
    if let Some((_, candidates)) = NAMES.iter().find(|(import, _)| *import == top) {
        let chosen = candidates.iter().find(|c| has(c)).unwrap_or(&candidates[0]);
        return Some(normalized(chosen));
    }
    // The same name, or with the usual additions.
    let guesses = [
        top.to_owned(),
        format!("python-{top}"),
        format!("py{top}"),
        format!("{top}-python"),
        format!("{top}-binary"),
    ];
    let chosen = guesses.iter().find(|g| has(g)).unwrap_or(&guesses[0]);
    Some(normalized(chosen))
}

/// What else the sandbox has to install, decided by how the kept code is written.
#[derive(Default)]
pub(crate) struct Needs {
    pub forms: bool,
    pub email: bool,
    pub templates: bool,
}

pub(crate) struct Packages {
    pub install: BTreeSet<String>,
    /// Imported and not installable, with the reason.
    pub missing: BTreeMap<String, &'static str>,
}

pub(crate) const UNDECLARED: &str =
    "imported but not in any list of the project's packages, so it is not installed";
const ADDRESS: &str = "not installed: it comes from a path, URL or Git repository, not pypi.org";
const OTHER_INDEX: &str = "not installed: the project takes it from another index than pypi.org";
const UNPROVEN: &str = "not installed: the project also uses another index than pypi.org, and no \
    lockfile shows that this one is from pypi.org";

/// `imports` are the dotted names imported by the kept files.
pub(crate) fn packages<'a>(
    imports: impl Iterator<Item = &'a str>,
    declared: &Declared,
    needs: &Needs,
) -> Packages {
    let mut wanted: BTreeSet<String> = imports
        .filter_map(|dotted| package_of(dotted, declared))
        .collect();
    wanted.insert("fastapi".to_owned());
    let has = |wanted: &BTreeSet<String>, name: &str| wanted.contains(name);
    // Declared drivers of a database library.
    if LOADS_DRIVERS.iter().any(|l| has(&wanted, l)) {
        let drivers = DRIVERS
            .iter()
            .filter(|d| declared.packages.contains_key(**d));
        wanted.extend(drivers.map(|d| (*d).to_owned()));
    }
    for (user, companions) in COMPANIONS {
        if has(&wanted, user) {
            let listed = companions.iter().filter(|c| {
                // What a `[extra]` asks for is as good as declared.
                declared.packages.contains_key(**c)
                    || declared
                        .packages
                        .get(user)
                        .is_some_and(|r| r.extras.iter().any(|e| c.starts_with(e.as_str())))
            });
            wanted.extend(listed.map(|c| (*c).to_owned()));
        }
    }
    // Named by nothing that is imported, but the app does not start without them.
    if needs.forms {
        wanted.insert("python-multipart".to_owned());
    }
    if needs.email {
        wanted.insert("email-validator".to_owned());
    }
    if needs.templates {
        wanted.insert("jinja2".to_owned());
    }
    // These come with FastAPI. With another index set up, FastAPI brings them from
    // pypi.org itself, so an unproven line of their own is not asked for.
    for bundled in ["starlette", "typing-extensions", "anyio", "pydantic"] {
        let listed = declared.packages.get(bundled);
        let kept = listed.is_some_and(|r| {
            !declared.other_index || r.source != Source::PyPi || declared.proven(bundled)
        });
        // `pydantic` is named even when no list has it: apps without lists import it.
        if !kept && (bundled != "pydantic" || declared.other_index) {
            wanted.remove(bundled);
        }
    }
    let mut install = BTreeSet::new();
    let mut missing = BTreeMap::new();
    for name in wanted {
        let locked = declared.locked.get(&name);
        let listed = declared.packages.get(&name);
        match (listed.map(|r| r.source), locked.copied()) {
            (Some(Source::Address), _) => {
                missing.insert(name, ADDRESS);
            }
            (Some(Source::OtherIndex), _) => {
                missing.insert(name, OTHER_INDEX);
            }
            // A lockfile says where each one comes from. One that cannot tell does not
            // stop the app from having FastAPI.
            (_, Some(Some(why))) if why != crate::pypi::PRIVATE || !essential(&name) => {
                let why = match why {
                    crate::pypi::BY_ADDRESS => ADDRESS,
                    crate::pypi::PRIVATE => UNPROVEN,
                    _ => OTHER_INDEX,
                };
                missing.insert(name, why);
            }
            (_, Some(_)) => {
                install.insert(name);
            }
            // With another index set up, a name may be a private one that somebody else
            // has published on pypi.org, however well known it looks.
            (_, None) if declared.other_index && !essential(&name) && !declared.proven(&name) => {
                missing.insert(name, UNPROVEN);
            }
            (Some(_), None) => {
                install.insert(name);
            }
            // FastAPI and what it cannot run without need no line of their own.
            (None, None) if essential(&name) => {
                install.insert(name);
            }
            // `sqlmodel` is built on it and brings it along.
            (None, None) if name == "sqlalchemy" && declared.packages.contains_key("sqlmodel") => {
                install.insert(name);
            }
            // Without any list, only well-known names are taken: a guessed one would
            // install whatever is published under it.
            (None, None) if !declared.listed && known(&name) => {
                install.insert(name);
            }
            (None, None) => {
                missing.insert(name, UNDECLARED);
            }
        }
    }
    Packages { install, missing }
}

/// Installed even when another index is set up: the framework and its server, which no
/// private index can stand for, and what FastAPI itself asks for under exactly these
/// names before it starts an app with forms, email fields or templates.
fn essential(name: &str) -> bool {
    const ESSENTIAL: [&str; 5] = [
        "fastapi",
        "uvicorn",
        "python-multipart",
        "email-validator",
        "jinja2",
    ];
    ESSENTIAL.contains(&name)
}

/// Well-known packages that FastAPI apps use, taken from a project that lists none.
fn known(name: &str) -> bool {
    const KNOWN: [&str; 30] = [
        "fastapi",
        "uvicorn",
        "pydantic",
        "pydantic-settings",
        "starlette",
        "python-multipart",
        "email-validator",
        "jinja2",
        "sqlalchemy",
        "sqlmodel",
        "pyjwt",
        "python-jose",
        "passlib",
        "bcrypt",
        "cryptography",
        "requests",
        "httpx",
        "python-dotenv",
        "pyyaml",
        "redis",
        "pymongo",
        "motor",
        "psycopg2-binary",
        "psycopg",
        "asyncpg",
        "pymysql",
        "aiosqlite",
        "itsdangerous",
        "argon2-cffi",
        "python-decouple",
    ];
    KNOWN.contains(&name)
}
