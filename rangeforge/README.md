# rangeforge

A self-contained **cyber range + automated exploitation platform** for learning and
practicing offensive security engineering. It chains recon → scanning → exploitation
→ post-exploitation against **intentionally vulnerable targets you own**, and wraps the
whole thing in a C2-style console to launch runs, watch them live, and review findings.

> ### ⚠️ Authorized use only
> rangeforge is built for a **controlled lab you own or are explicitly authorized to
> test**. Every action passes through a safety guard (`core/safety.py`) that refuses any
> target not declared in [`scope.yaml`](scope.yaml) and refuses public/internet-routable
> addresses by default. Do not point this at systems you do not own or have written
> permission to test. Using offensive tooling against systems without authorization is
> illegal.

## Status

Phase 1 (Foundation & safety) is in place:

- `scope.yaml` — the only targets the engine may touch.
- `core/scope.py` — loads and validates the scope; rejects inconsistent/public scopes.
- `core/safety.py` — the `Guard` every module must call before touching a target, plus
  a process-wide **kill switch**.
- `core/audit.py` — append-only JSON audit log of every allow/deny decision.
- `core/models.py` — shared `Finding` / `RunResult` models.
- `tests/test_safety.py` — proves out-of-scope and public targets are refused, and the
  kill switch halts everything.

See the roadmap for what's next (the Range, the Engine MVP, the Console).

## Running the tests

```bash
cd rangeforge
python -m pip install -r requirements.txt
python -m pytest -q
```

## How the safety model works

1. Targets live in `scope.yaml` as named entries, each inside a declared
   `allowed_networks` CIDR (lab-owned RFC1918 / host-only ranges).
2. `Scope.load()` validates the file on load — a scope that lists a public target while
   `allow_public: false` refuses to load at all.
3. At runtime, every module calls `Guard.check(target, action=..., module=...)`:
   - kill switch engaged → refuse everything;
   - target not a literal in-scope IP or declared name → refuse;
   - IP outside allowed networks, or public while `allow_public` is false → refuse;
   - otherwise allow, and record the decision to the audit log.

This is the project's backbone: if the guard holds, the engine is structurally
incapable of acting outside the declared lab scope.
