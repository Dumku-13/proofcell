// Proofcell's stand-in for the `sqlite3` package, on Node's built-in `node:sqlite`.
// It is not the sqlite3 package: that one needs an install script for its native part,
// and install scripts are never run. The queries still run on real SQLite.
"use strict";
const { EventEmitter } = require("node:events");
const fs = require("node:fs");
const path = require("node:path");
const { DatabaseSync } = require("node:sqlite");

// In the order of SQLite's primary result codes, which is also their value.
const RESULTS = [
  "OK", "ERROR", "INTERNAL", "PERM", "ABORT", "BUSY", "LOCKED", "NOMEM", "READONLY",
  "INTERRUPT", "IOERR", "CORRUPT", "NOTFOUND", "FULL", "CANTOPEN", "PROTOCOL", "EMPTY",
  "SCHEMA", "TOOBIG", "CONSTRAINT", "MISMATCH", "MISUSE", "NOLFS", "AUTH", "FORMAT",
  "RANGE", "NOTADB",
];
const BUSY = 5;
const CANTOPEN = 14;
const MISUSE = 21;
const RANGE = 25;

const OPEN_READONLY = 0x1;
const OPEN_READWRITE = 0x2;
const OPEN_CREATE = 0x4;
const OPEN_URI = 0x40;
const OPEN_FULLMUTEX = 0x10000;
const OPEN_SHAREDCACHE = 0x20000;
const OPEN_PRIVATECACHE = 0x40000;

/** An error shaped as sqlite3 gives it: `SQLITE_ERROR: near "x": syntax error`. */
function failure(errno, text) {
  const code = `SQLITE_${RESULTS[errno] || "ERROR"}`;
  const error = new Error(`${code}: ${text}`);
  error.errno = errno;
  error.code = code;
  return error;
}

function translate(error) {
  if (error.code === "ERR_SQLITE_ERROR") return failure(error.errcode & 0xff, error.message);
  if (/unknown named parameter/i.test(error.message)) {
    return failure(RANGE, "column index out of range");
  }
  if (typeof error.code === "string" && error.code.startsWith("ERR_")) {
    return failure(MISUSE, error.message);
  }
  return error;
}

/** A value as sqlite3 would bind it: whole 32-bit numbers as integers, the rest as is. */
function bound(value) {
  if (value === undefined || value === null) return null;
  if (typeof value === "boolean") return value ? 1n : 0n;
  if (typeof value === "number") {
    return Number.isInteger(value) && value >= -0x80000000 && value <= 0x7fffffff
      ? BigInt(value)
      : value;
  }
  if (typeof value === "string" || typeof value === "bigint" || ArrayBuffer.isView(value)) {
    return value;
  }
  if (value instanceof Date) return value.getTime();
  return String(value);
}

/** The arguments to hand to `node:sqlite` for what the app passed. */
function bindings(params) {
  const only = params.length === 1 ? params[0] : undefined;
  if (Array.isArray(only)) return only.map(bound);
  const named =
    only !== null && typeof only === "object" && !ArrayBuffer.isView(only) && !(only instanceof Date);
  if (!named) return params.map(bound);
  const keys = Object.keys(only);
  if (keys.length && keys.every((key) => /^[1-9]\d{0,3}$/.test(key))) {
    const list = new Array(Math.max(...keys.map(Number))).fill(null);
    for (const key of keys) list[Number(key) - 1] = bound(only[key]);
    return list;
  }
  const values = Object.create(null);
  for (const key of keys) values[key] = bound(only[key]);
  return [values];
}

/** A result row as sqlite3 gives it: a plain object, numbers, and buffers for blobs. */
function read(row) {
  const out = { ...row };
  for (const key of Object.keys(out)) {
    const value = out[key];
    if (typeof value === "bigint") out[key] = Number(value);
    else if (value instanceof Uint8Array) {
      out[key] = Buffer.from(value.buffer, value.byteOffset, value.byteLength);
    }
  }
  return out;
}

function split(args) {
  const callback = typeof args[args.length - 1] === "function" ? args.pop() : undefined;
  return [args, callback];
}

/** The prepared statement, or null for SQL with nothing to run, which sqlite3 accepts. */
function compile(handle, sql) {
  let statement;
  try {
    statement = handle.prepare(sql);
  } catch (error) {
    if (error.code === "ERR_INVALID_ARG_VALUE" && /no statements/.test(error.message)) return null;
    throw error;
  }
  statement.setReadBigInts(true);
  statement.setAllowBareNamedParameters(false);
  return statement;
}

function openHandle(filename, mode) {
  if (typeof filename !== "string") throw failure(MISUSE, "a file name is expected");
  const name = filename === "" ? ":memory:" : filename;
  const writable = Boolean(mode & OPEN_READWRITE);
  if (name !== ":memory:" && !(mode & OPEN_CREATE) && !fs.existsSync(name)) {
    throw failure(CANTOPEN, "unable to open database file");
  }
  // Settings as the sqlite3 package has them, which differ from Node's defaults.
  return new DatabaseSync(name, {
    readOnly: !writable,
    timeout: 0,
    enableForeignKeyConstraints: false,
    enableDoubleQuotedStringLiterals: true,
    defensive: false,
  });
}

class Database extends EventEmitter {
  constructor(filename, mode, callback) {
    super();
    if (typeof mode === "function") [callback, mode] = [mode, undefined];
    mode ??= OPEN_READWRITE | OPEN_CREATE | OPEN_FULLMUTEX;
    this.filename = filename;
    this.mode = mode;
    this.open = false;
    this._handle = null;
    this._queue = [];
    this._busyTimeout = 1000;
    this._push({
      run: () => {
        this._handle = openHandle(filename, mode);
        this.open = true;
      },
      done: (error) => {
        if (error) {
          if (callback) callback.call(this, error);
          else this.emit("error", error);
          return;
        }
        if (callback) callback.call(this, null);
        this.emit("open");
      },
    });
  }

  // One operation at a time, in the order asked for, each answered on a later turn of the
  // event loop. A locked database is waited for without blocking, so that the connection
  // holding the lock can finish.
  _push(operation) {
    this._queue.push(operation);
    if (this._queue.length === 1) setImmediate(() => this._step());
  }

  _step() {
    const operation = this._queue[0];
    let error = null;
    let result;
    try {
      result = operation.run();
    } catch (thrown) {
      error = translate(thrown);
      if (error.errno === BUSY && operation.retry) {
        operation.since ??= Date.now();
        if (Date.now() - operation.since < this._busyTimeout) {
          setTimeout(() => this._step(), 5);
          return;
        }
      }
    }
    this._queue.shift();
    if (this._queue.length) setImmediate(() => this._step());
    operation.done(error, result);
  }

  _live() {
    if (!this._handle) throw failure(MISUSE, "Database is closed");
    return this._handle;
  }

  _execute(method, sql, args) {
    const [params, callback] = split(args);
    new Statement(this, sql)._queue(method, params, callback);
    return this;
  }

  run(sql, ...args) {
    return this._execute("run", sql, args);
  }

  get(sql, ...args) {
    return this._execute("get", sql, args);
  }

  all(sql, ...args) {
    return this._execute("all", sql, args);
  }

  each(sql, ...args) {
    const callbacks = [];
    while (typeof args[args.length - 1] === "function") callbacks.unshift(args.pop());
    new Statement(this, sql)._each(args, callbacks[0], callbacks[1]);
    return this;
  }

  map(sql, ...args) {
    const [params, callback] = split(args);
    return this.all(sql, ...params, (error, rows) => {
      if (!callback) return;
      if (error) return callback(error);
      const result = {};
      const keys = rows.length ? Object.keys(rows[0]) : [];
      for (const row of rows) result[row[keys[0]]] = keys.length > 2 ? row : row[keys[1]];
      return callback(null, result);
    });
  }

  prepare(sql, ...args) {
    const [params, callback] = split(args);
    const statement = new Statement(this, sql);
    statement._prepare(params, callback);
    return statement;
  }

  _simple(run, callback, retry) {
    this._push({
      run,
      retry,
      done: (error) => {
        if (callback) callback.call(this, error);
        else if (error) this.emit("error", error);
      },
    });
    return this;
  }

  exec(sql, callback) {
    // Running several statements again would repeat the ones that already ran.
    const single = !/;\s*\S/.test(String(sql));
    return this._simple(
      () => {
        this.emit("trace", sql);
        this._live().exec(sql);
      },
      callback,
      single,
    );
  }

  close(callback) {
    this._push({
      run: () => {
        this._live().close();
        this._handle = null;
        this.open = false;
      },
      done: (error) => {
        if (callback) callback.call(this, error);
        else if (error) this.emit("error", error);
        if (!error) this.emit("close");
      },
    });
  }

  wait(callback) {
    return this._simple(() => {}, callback);
  }

  serialize(callback) {
    if (callback) callback.call(this);
    return this;
  }

  parallelize(callback) {
    if (callback) callback.call(this);
    return this;
  }

  configure(option, value) {
    if (option === "busyTimeout") {
      this._simple(() => {
        this._busyTimeout = Number(value) || 0;
      });
    }
    return this;
  }

  interrupt() {}

  loadExtension(_path, callback) {
    return this._simple(() => {
      throw failure(1, "extensions cannot be loaded in the sandbox");
    }, callback);
  }
}

class Statement extends EventEmitter {
  constructor(database, sql) {
    super();
    if (typeof sql !== "string") throw new TypeError("SQL query expected");
    this.database = database;
    this.sql = sql;
    this.lastID = undefined;
    this.changes = undefined;
    this._compiled = undefined;
    this._params = [];
    this._rows = null;
    this._at = 0;
    this._finalized = false;
  }

  _ready() {
    if (this._finalized) throw failure(MISUSE, "Statement is already finalized");
    const handle = this.database._live();
    if (this._compiled === undefined) this._compiled = compile(handle, this.sql);
    return this._compiled;
  }

  _bind(params) {
    if (!params.length) return;
    this._params = bindings(params);
    this._rows = null;
  }

  _fail(error, callback) {
    if (callback) callback.call(this, error);
    else this.emit("error", error);
  }

  _prepare(params, callback) {
    this.database._push({
      run: () => {
        this._ready();
        this._bind(params);
      },
      retry: true,
      done: (error) => {
        if (error) this._fail(error, callback);
        else if (callback) callback.call(this, null);
      },
    });
  }

  _queue(method, params, callback) {
    this.database._push({
      retry: true,
      run: () => {
        const statement = this._ready();
        this._bind(params);
        this.database.emit("trace", this.sql);
        if (method === "run") {
          const info = statement?.run(...this._params);
          this.lastID = Number(info?.lastInsertRowid ?? 0);
          this.changes = Number(info?.changes ?? 0);
          return undefined;
        }
        if (method === "all") return statement ? statement.all(...this._params).map(read) : [];
        // `get` again without new values hands out the next row.
        if (this._rows === null) {
          this._rows = statement ? statement.all(...this._params).map(read) : [];
          this._at = 0;
        }
        return this._rows[this._at++];
      },
      done: (error, result) => {
        if (error) return this._fail(error, callback);
        if (!callback) return undefined;
        if (method === "run") return callback.call(this, null);
        return callback.call(this, null, result);
      },
    });
    return this;
  }

  _each(params, onRow, onEnd) {
    this.database._push({
      retry: true,
      run: () => {
        const statement = this._ready();
        this._bind(params);
        return statement ? statement.all(...this._params).map(read) : [];
      },
      done: (error, rows) => {
        if (error) return this._fail(error, onRow);
        for (const row of rows) onRow?.call(this, null, row);
        return onEnd?.call(this, null, rows.length);
      },
    });
    return this;
  }

  bind(...args) {
    const [params, callback] = split(args);
    this._prepare(params, callback);
    return this;
  }

  run(...args) {
    return this._queue("run", ...split(args));
  }

  get(...args) {
    return this._queue("get", ...split(args));
  }

  all(...args) {
    return this._queue("all", ...split(args));
  }

  each(...args) {
    const callbacks = [];
    while (typeof args[args.length - 1] === "function") callbacks.unshift(args.pop());
    return this._each(args, callbacks[0], callbacks[1]);
  }

  map(...args) {
    const [params, callback] = split(args);
    return this.all(...params, (error, rows) => {
      if (!callback) return;
      if (error) return callback(error);
      const result = {};
      const keys = rows.length ? Object.keys(rows[0]) : [];
      for (const row of rows) result[row[keys[0]]] = keys.length > 2 ? row : row[keys[1]];
      return callback(null, result);
    });
  }

  reset(callback) {
    this.database._push({
      run: () => {
        this._rows = null;
      },
      done: () => callback?.call(this, null),
    });
    return this;
  }

  finalize(callback) {
    this.database._push({
      run: () => {
        this._finalized = true;
        this._compiled = undefined;
        this._rows = null;
      },
      done: () => callback?.call(this, null),
    });
    return this.database;
  }
}

const opened = new Map();

/** `sqlite3.cached`: one connection per file. */
function CachedDatabase(filename, mode, callback) {
  if (filename === "" || filename === ":memory:") return new Database(filename, mode, callback);
  const key = path.resolve(filename);
  const known = opened.get(key);
  if (!known) {
    const database = new Database(filename, mode, callback);
    opened.set(key, database);
    return database;
  }
  const then = typeof mode === "function" ? mode : callback;
  if (then) known.wait(() => then.call(known, null));
  return known;
}

const version = (() => {
  const handle = new DatabaseSync(":memory:");
  const row = handle.prepare("SELECT sqlite_version() AS v, sqlite_source_id() AS s").get();
  handle.close();
  return row;
})();

exports.Database = Database;
exports.Statement = Statement;
exports.cached = { Database: CachedDatabase };
exports.verbose = () => module.exports;
exports.OPEN_READONLY = OPEN_READONLY;
exports.OPEN_READWRITE = OPEN_READWRITE;
exports.OPEN_CREATE = OPEN_CREATE;
exports.OPEN_URI = OPEN_URI;
exports.OPEN_FULLMUTEX = OPEN_FULLMUTEX;
exports.OPEN_SHAREDCACHE = OPEN_SHAREDCACHE;
exports.OPEN_PRIVATECACHE = OPEN_PRIVATECACHE;
exports.VERSION = version.v;
exports.SOURCE_ID = version.s;
exports.VERSION_NUMBER = version.v
  .split(".")
  .reduce((total, part) => total * 1000 + Number(part), 0);
RESULTS.forEach((name, value) => {
  exports[name] = value;
});
