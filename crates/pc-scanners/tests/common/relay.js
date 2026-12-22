// Test relay. Runs inside the fixture container, which has no network: reads one
// JSON command per line on stdin, talks to the app on loopback, and records what
// the app sends to the callback listener.
const http = require("node:http");
const readline = require("node:readline");

const callbacks = [];
const LIMIT = 256 * 1024;

const listener = http.createServer((req, res) => {
  let body = "";
  req.on("data", (chunk) => (body = (body + chunk).slice(0, LIMIT)));
  req.on("end", () => {
    const headers = {};
    for (const [k, v] of Object.entries(req.headers)) headers[k] = String(v);
    callbacks.push({ method: req.method, path: req.url, headers, body });
    res.end("ok");
  });
});

const reply = (message) => process.stdout.write(JSON.stringify(message) + "\n");

function send(id, request) {
  const started = Date.now();
  const headers = { ...request.headers };
  if (request.body != null) headers["content-length"] = Buffer.byteLength(request.body);
  let done = false;
  const finish = (message) => {
    if (done) return;
    done = true;
    reply({ id, ...message });
  };
  let out;
  try {
    out = http.request(
      { host: "127.0.0.1", port: 3000, method: request.method, path: request.path, headers, agent: false },
      (res) => {
        const chunks = [];
        let size = 0;
        let truncated = false;
        res.on("data", (chunk) => {
          if (size < LIMIT) chunks.push(chunk);
          else truncated = true;
          size += chunk.length;
        });
        res.on("end", () => {
          const merged = {};
          for (const [k, v] of Object.entries(res.headers)) {
            merged[k] = Array.isArray(v) ? v.join(k === "set-cookie" ? "\n" : ", ") : String(v);
          }
          finish({
            response: {
              status: res.statusCode,
              headers: merged,
              body: Buffer.concat(chunks).toString("utf8").slice(0, LIMIT),
              truncated,
              duration_ms: Date.now() - started,
            },
          });
        });
      },
    );
  } catch (err) {
    return finish({ error: err.code || err.message });
  }
  out.setTimeout(8000, () => {
    finish({ error: "timeout" });
    out.destroy();
  });
  out.on("error", (err) => finish({ error: err.code || err.message }));
  out.end(request.body ?? undefined);
}

listener.listen(9000, "127.0.0.1", () => {
  readline.createInterface({ input: process.stdin }).on("line", (line) => {
    const command = JSON.parse(line);
    if (command.callbacks) reply({ id: command.id, callbacks: callbacks.splice(0) });
    else send(command.id, command.request);
  }).on("close", () => process.exit(0));
  // Wait for the app before saying the relay is ready.
  const probe = () => {
    const socket = require("node:net").connect(3000, "127.0.0.1");
    socket.on("connect", () => {
      socket.destroy();
      reply({ ready: true });
    });
    socket.on("error", () => setTimeout(probe, 100));
  };
  probe();
});
