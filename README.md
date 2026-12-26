# Proofcell

Security-test one endpoint of your own Node/Express or Python/FastAPI project in a throwaway sandbox on your own
machine. Proofcell copies your project, maps what the endpoint needs, rebuilds just that in an
isolated Docker network, attacks it, shows the proof, and removes everything afterwards.

Only for code you own or may test.

## Start

Needs Windows with [Docker Desktop](https://docs.docker.com/desktop/) running,
[Rust](https://rustup.rs) 1.90 or later with the MSVC build tools, Node 24 and pnpm.

```powershell
powershell -ExecutionPolicy Bypass -File start.ps1
```

This builds the UI and the server and opens the start link in your browser. The link holds a token that
is new at every start; the server refuses requests without it.
The first build takes about three minutes, later starts a few seconds. To try it, import one of the two
sample apps the start page offers, `fixtures/vuln-express` or `fixtures/vuln-fastapi`. Both are vulnerable
on purpose; `fixtures/fixed-express` and `fixtures/fixed-fastapi` are the same apps without the flaws.

## How it stays contained

- The sandbox network has no route to the internet, your network or your machine, and publishes no
  ports. Requests go through a gateway container whose only destination is the tested app.
- Containers run without root, capabilities or a writable root file system, with memory, CPU,
  process and time limits.
- Your original folder is only read. `.env` files, keys and similar are never copied; the sandbox
  gets generated fake values.
- Every action is checked against the list of sandboxes Proofcell created and written to
  `.proofcell/audit.jsonl`. The kill switch stops all runs, removes all sandboxes and stays on
  until you turn it off.
- The server listens on 127.0.0.1 only and refuses requests coming from other web pages.

Docker containers share a kernel, so this is not a boundary for running malware. Installing npm
or Python packages is a separate build step that does use the network. No code of a package runs in it: npm's install
scripts are off, and of Python packages only ready-made wheels are taken.

## Settings for a project

An optional `proofcell.json` in the project root makes tests sharper: identities for the
authorization matrix, which role may reach what, and example requests. See
[fixtures/vuln-express/proofcell.json](fixtures/vuln-express/proofcell.json). Use fake values only.
For an upload, name the file under `samples` like any other body field, for example `"photo": "cat.png"`; its type
follows the ending.

The same settings can be kept in Proofcell itself, so that the project needs no extra file. They then take the
place of the project's own `proofcell.json`, also after copying the project again, until you give them up.

An app that checks at start for files only a build makes, such as `dist/index.html`, can be tested
without building it: list them under `"placeholders"`. Each is created empty in the sandbox (a `.json` file
holds `{}`) and shown as mocked. A listed file the project does have is copied as it is.

Lockfiles of npm (`package-lock.json`) and pnpm (`pnpm-lock.yaml`, versions 6 and 9) decide which package versions
are installed. If a lockfile no longer matches `package.json`, the run stops and names the packages and the command that
brings it up to date. Installed packages are kept as Docker images for the next run, at most 3 GB, also after a project is
removed from Proofcell.

An app gets 90 seconds to start. If it does not, the run says what it was doing: listening on another port, still
working, or waiting for something the sandbox does not have.

## FastAPI projects

Endpoints, inputs and the needed files are read from the source, without running it. The app then runs in the sandbox under
`uvicorn` on Python 3.13. What is different from Express:

- Packages come from pypi.org only, and only as wheels. What has none, comes from a path, URL or Git repository, or may come
  from a private index is not installed. The result names it, because the app may behave differently without it.
- If a project uses another index anywhere, a package counts as public only where a lockfile says so. An index setting or included
  list Proofcell cannot read counts as another index.
- Versions come from `uv.lock`, `poetry.lock` or `Pipfile.lock`, otherwise from `requirements*.txt`. A locked version without a wheel for
  Python 3.13 is replaced by one that has it; if the rest then no longer fits together, the lockfile is not followed. The result
  says so in both cases. Without any version pip takes the newest that fits, and the log says for which.
- Routes under a prefix or in code that cannot be read from the source are not listed, and the endpoint map says so.

## Semgrep

A second source scanner, [Semgrep](https://semgrep.dev), can be installed from the scan page. It is a Docker image of about 449 MB and is
downloaded only when you say so. It runs without any network and with Proofcell's own rules; your source does not leave the
machine. For Express it adds to Proofcell's own analysis. For FastAPI it is the only source scanner: without it, the source of a
FastAPI project is reported as not tested.

## Reading a result

"Passed" means that requests reached the code and showed nothing. "Inconclusive" means that nothing was proven, and
says why; most often the ordinary request was refused, and one that works is needed under `samples`. "Skipped" means the
check does not apply. A run with inconclusive checks is not a clean result.

Replay sends a finding's request again to a fresh sandbox. It says "Could not judge" where one new request cannot settle it:
environment leaks, server-side requests (SSRF), boolean SQL injection, operator injection, a path traversal that still
answers, validation findings other than stack traces, and findings from the source. A server error can confirm a finding
but never clears it. Being asked to sign in clears only findings about missing sign-in or rights.

## Development

| | |
|---|---|
| All fast tests | `cargo test --workspace` |
| Tests that need Docker | `cargo test --workspace -- --ignored` |
| Lint | `cargo clippy --workspace --all-targets` |
| UI | `cd ui`, then `pnpm dev`, `pnpm test`, `pnpm lint` |

[API.md](API.md) describes the HTTP API and how the crates fit together,
[DECISIONS.md](DECISIONS.md) why things are the way they are. `rangeforge/` is the earlier Python
prototype the safety rules come from.
