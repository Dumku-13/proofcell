// The only way in and out of a sandbox. The host talks to it over stdin/stdout,
// one JSON object per line. Requests go to the app container and nowhere else.
"use strict";
const http = require("node:http");
const net = require("node:net");
const os = require("node:os");

const APP_HOST = "app";
const APP_PORT = Number(process.env.APP_PORT);
const CALLBACK_PORT = Number(process.env.CALLBACK_PORT);
const MAX_BODY = 256 * 1024;
const MAX_CALLBACK_BODY = 16 * 1024;
const MAX_CALLBACKS = 500;

const send = (message) => process.stdout.write(JSON.stringify(message) + "\n");

function headersOf(raw) {
  const headers = {};
  for (let i = 0; i < raw.length; i += 2) {
    const name = raw[i].toLowerCase();
    const value = raw[i + 1];
    if (Object.hasOwn(headers, name)) {
      headers[name] += (name === "set-cookie" ? "\n" : ", ") + value;
    } else {
      headers[name] = value;
    }
  }
  return headers;
}

function read(stream, limit, done) {
  const chunks = [];
  let size = 0;
  let truncated = false;
  stream.on("data", (chunk) => {
    const room = limit - size;
    if (chunk.length > room) truncated = true;
    if (room > 0) {
      chunks.push(chunk.subarray(0, room));
      size += Math.min(room, chunk.length);
    }
    // An endless response is cut off once we have enough of it.
    if (truncated) finish();
  });
  let finished = false;
  function finish() {
    if (finished) return;
    finished = true;
    done(Buffer.concat(chunks).toString("utf8"), truncated);
  }
  stream.on("end", finish);
  stream.on("error", finish);
  stream.on("aborted", finish);
}

function request(message) {
  const { id, method, path, headers, body, timeout } = message;
  const started = Date.now();
  let answered = false;
  const answer = (reply) => {
    if (answered) return;
    answered = true;
    clearTimeout(timer);
    req.destroy();
    send({ id, ...reply });
  };
  let req;
  let timer;
  try {
    if (typeof path !== "string" || path[0] !== "/") throw new Error("path must start with /");
    const all = { ...headers };
    if (body !== null && body !== undefined) all["content-length"] = Buffer.byteLength(body);
    req = http.request({ host: APP_HOST, port: APP_PORT, method, path, headers: all, agent: false });
  } catch (error) {
    send({ id, error: String(error.message || error) });
    return;
  }
  timer = setTimeout(() => answer({ timeout: true }), timeout);
  req.on("response", (res) => {
    read(res, MAX_BODY, (text, truncated) =>
      answer({
        status: res.statusCode,
        headers: headersOf(res.rawHeaders),
        body: text,
        truncated: truncated || !res.complete,
        // The app stopped sending before the end, and not because of our limit.
        incomplete: !truncated && !res.complete,
        ms: Date.now() - started,
      }),
    );
  });
  req.on("error", (error) => answer({ error: String(error.message || error) }));
  req.end(body ?? undefined);
}

function probe({ id, host, port }) {
  const socket = net.connect({ host, port });
  const finish = (ok) => {
    socket.destroy();
    send({ id, ok });
  };
  socket.setTimeout(1000, () => finish(false));
  socket.once("connect", () => finish(true));
  socket.once("error", () => finish(false));
}

let callbacks = 0;
const listener = http.createServer((req, res) => {
  read(req, MAX_CALLBACK_BODY, (body) => {
    if (callbacks++ < MAX_CALLBACKS) {
      send({
        callback: { method: req.method, path: req.url, headers: headersOf(req.rawHeaders), body },
      });
    }
    res.writeHead(200, { "content-type": "text/plain" });
    res.end("ok");
  });
});

let pending = "";
process.stdin.setEncoding("utf8");
process.stdin.on("data", (chunk) => {
  pending += chunk;
  let newline;
  while ((newline = pending.indexOf("\n")) >= 0) {
    const line = pending.slice(0, newline);
    pending = pending.slice(newline + 1);
    let message;
    try {
      message = JSON.parse(line);
    } catch {
      continue;
    }
    if (message.op === "http") request(message);
    else if (message.op === "probe") probe(message);
    // The kernel's clock, which restarting a container does not set back.
    else if (message.op === "uptime") send({ id: message.id, seconds: Math.ceil(os.uptime()) });
  }
});
// The host is gone, so nothing is listening for answers.
process.stdin.on("end", () => process.exit(0));

listener.listen(CALLBACK_PORT, "0.0.0.0", () => send({ ready: true }));
