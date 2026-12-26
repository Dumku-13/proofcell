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
| Only packages from the public npm registry are installed; the rest is shown as missing | Git, URL, file and folder dependencies can run code during the install even with scripts disabled. Cost: packages from a private registry or mirror are left out too |
| Findings in one file merge only if they share rule and name, and keep that identity | A merged identity made of its members or their lines changed with any edit, so a comparison said "fixed" with secrets still there |
| `placeholders` in `proofcell.json` creates stand-in files (empty; `{}` for `.json`), never in place of a real one | Unbuilt projects stop at their own start-up checks. Every made-up file is labelled as mocked, so it cannot pass for the app's own |
| A lockfile entry without an address counts as public unless the project's registry settings say otherwise | npm can leave addresses out, and 1,037 of Juice Shop's 1,107 packages could not be checked before |
| Of `.npmrc`, only registry addresses are copied | Without them private packages would pass for public ones; the rest can hold tokens |
| `sqlite3` is replaced by a stand-in on `node:sqlite`, shown as mocked | Its native part needs an install script, and those are never run. Queries still run on real SQLite |
| `/app` is a copy in memory, filled at every start | Apps write next to their code; the image and the rest of the file system stay read-only |
| Only the config files of the environment the app runs as are copied | Production settings are where real passwords are usually written |
| Settings can be kept in Proofcell instead of the project's `proofcell.json`. They go into a new copy, which replaces the old one only if it can be analyzed | The user's folder stays untouched, and a mistake in the settings cannot break a project |
| What went wrong around a run (`Session.warnings`) is separate from why it stopped (`Session.error`) | A sandbox left running was hidden behind a crash trace, or behind "cancelled" |
| A middleware that also runs on the app's sign-in route guards nothing, whatever its name | `express-session` and the like run everywhere, so every public page was reported as missing a sign-in |
| Headers that frame the request (`content-type`, `content-length`, ...) are never inputs | A made-up content type hid the whole body from the app: Juice Shop's login injection was missed |
| A refusal counts as an answer only on a sign-in endpoint whose ordinary request works | There 401 is the verdict on the changed input. Anywhere else a session may have ended, and "passed" would be wrong |
| A file is left out of an endpoint's results only if nothing the endpoint uses loads it. Loaded, but no use of it found: shown with low confidence and the reason | A review found eight ways in which following imports by name misses code that runs. A miss may rank a finding lower, but never hide it |
| A source finding in code that routes share is reported once for each route whose input gets there | One finding for the helper blamed routes that call it safely. Cost: such findings got a new identity once |
| A redirect check must also refuse backslashes | Express 5.3 sends `/\host` as it is and browsers go to `host`. The source scan and the fixed sample app used to accept a check for `//` alone |
| Installed packages are an image of their own, named after their content | The same packages are installed once, also after a project is deleted, synced or imported again. Without a lockfile the versions stay those of the first install |
| The server keeps the last project it analysed in memory | Reading a large project takes seconds and was repeated for every endpoint. One at a time: Juice Shop takes about 120 MB. Dropped when the copy is replaced or deleted |
| An uploaded file is an input of its own kind, `file`, whose value is the name the client gives it | The name is what upload flaws are about, and every existing check works on it. The content is one line of text; checks that need JSON are skipped, with the reason |
| A check that provokes server errors stays inconclusive when the ordinary request already ends in one | Any change to a failing request "fails" too, so it blamed inputs that had nothing to do with it (seen on Juice Shop, where a built file is missing) |
| A source finding inside a handler belongs to the endpoint of that handler, wherever the handler is written | Endpoints that only load the same file were blamed for it. A handler that serves two endpoints names neither |
| No check passes on an endpoint whose ordinary request never succeeded, unless one of its own requests did | On Juice Shop `/redirect` answered 406 to everything, and "open redirect: passed" stood next to a real open redirect |
| A lockfile that no longer matches `package.json` stops the build | npm would quietly install other versions, and the run would test something the project does not run. What cannot be judged for certain, such as tags and prereleases, is left to npm |
| A sample request is spliced into the settings text instead of writing the whole file anew | The user's own order and layout stay. The audit log names the endpoint only, because a request can hold a password |
| For an endpoint that refuses some callers, an example value is told only if everything else is refused plainly at that place and the code speaks of the value nowhere else | A value the code compares with can be the very one that opens a closed door. The rule is an allow list, because judging forms one by one kept missing some |
| A redirect that is the same as the ordinary request's never passes an access check | A sign-in page and a granted page can both be a 302, and "passed" stood on routes that let everyone in |
| Files the running app looks for and does not find are named, never made up on their own | A stand-in changes what is tested, so the user asks for it with `placeholders` |
| Semgrep comes as a Docker image, runs without any network and with our own rules only | Nothing is installed on the machine and no source leaves it. Rules of its registry would need the network and carry a licence of their own |
| Semgrep is downloaded only when the user says so, and every scan or run without it says that it was missing | 449 MB nobody asked for would be a surprise, and a scan that silently did less would look like a cleaner project |
| What only Semgrep found is closed only by a scan or run in which Semgrep took part. What our own analysis found does not wait for it | A finding must not disappear because the tool that sees it was not there |
| Semgrep's result is kept for each copy of a project, in memory | A copy never changes, and a run per endpoint would repeat the same minute of work |
| The source of a FastAPI project is read by Semgrep alone | A second analysis of our own, for Python, would be as large as the first. Without Semgrep the static suite is inconclusive |
| Python packages are installed as wheels only, by a user of its own into a folder of its own, and the app finds them through a file added afterwards | Building a package runs its code, with network. Installed as root into the system, a package could replace `sh`, `timeout` or parts of pip itself |
| When a Python project names any other index, or one of its settings cannot be read, a package counts as public only with proof from a lockfile. Unknown options of pip count as another index | A private name looked up on pypi.org tells others about it, and somebody else's package of that name would be installed. A list of all spellings pip takes was never complete |
| Of `pip.conf` the import keeps one fact: that there is another index | The file can hold passwords, but without the fact private packages would pass for public ones |
| A locked Python version without a wheel for the sandbox's Python is given up before the package, and the lockfile only when the rest no longer fits. The result says which | Without the package the app often does not start; with another version it is close to the real one, but not the same |
| Packages left out of the sandbox are listed with the stand-ins in the result | An app that goes on without a missing package is not the app that was meant |
| A FastAPI app gets the sandbox's own database address, of what the project says only the driver is kept | The project's address can hold a real password. The driver is part of the address in SQLAlchemy |
| Routes whose path cannot be read for certain are not listed, and the map says so | A test of a wrong path gets 404 everywhere and would look like a pass |
| An image gets its name when it is finished, and only if nobody else has given it by then | A lock on a file makes looking and naming one step for all servers; the other locks cover one server. Two servers that installed the same packages at once took the name from each other: a build failed, or an image stayed without any name |
| After a stopped build, the one step Docker did not tell of is looked for by the step it was made on | Docker finishes a step it has begun although nobody listens any more. It stayed on disk in 3 of 14 tries |
