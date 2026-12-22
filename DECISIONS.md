# Decisions

| Decision | Why |
|---|---|
| Cargo workspace `crates/pc-*` instead of the brief's `engine/` and `scanners/` folders | Same ownership split, normal Rust layout. Engine owns `pc-analyzer` + `pc-sandbox`, scanners own `pc-scanners` + `fixtures/` |
| Host reaches the sandbox through a gateway container over stdin/stdout, with no published ports | Docker does not publish ports on internal networks, and a relay with a second network would have an internet route. Spike on Docker 29.6.1: relay works; internet, DNS and host are unreachable |
| TypeScript types generated from Rust with `ts-rs` | The UI cannot drift from the API |
| Checks report `passed`, `failed`, `inconclusive` or `skipped` | "No finding" must never look the same as "not tested" |
| Leaks and SSRF are proven with planted canaries and a callback listener | Evidence instead of pattern guessing |
| `.env*` files are never copied on import | They hold real secrets. Sandboxes get generated fake values |
| Local API checks `Host`, `Origin` and content type | Otherwise any web page could make the server import folders |
| Kill switch is stored and survives a restart | Fails safe |
| Session token per start, UI on `proofcell.localhost` | Docker Desktop lets containers reach the host's loopback, so an open local API is not enough. Cookies are shared between ports, so the UI gets a host name of its own |
| Accepted: the start link is briefly visible in a process argument, and a hostile local server could steer the browser to `proofcell.localhost` on its own port | Both need a program that already runs as the user, outside our sandbox |
- **Only packages from the public npm registry are installed.** Git, URL, file and folder dependencies can run code during
  the install even with scripts disabled, so they are left out and shown as missing. The cost: packages from a private
  registry or mirror are left out too, so endpoints that need them cannot be tested fully yet.
