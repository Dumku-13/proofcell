# The Python twin of relay.js, for the FastAPI fixtures. It runs inside the fixture
# container, which has no network: reads one JSON command per line on stdin, talks to
# the app on loopback, and records what the app sends to the callback listener.
import http.client
import json
import os
import socket
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

PORT = int(os.environ.get("PC_PORT", "8000"))
LIMIT = 256 * 1024
callbacks = []


class Listener(BaseHTTPRequestHandler):
    def handle_one_request(self):
        self.raw_requestline = self.rfile.readline(65537)
        if not self.raw_requestline or not self.parse_request():
            self.close_connection = True
            return
        length = int(self.headers.get("content-length") or 0)
        body = self.rfile.read(min(length, LIMIT)).decode("utf-8", "replace")
        headers = {k.lower(): v for k, v in self.headers.items()}
        callbacks.append(
            {"method": self.command, "path": self.path, "headers": headers, "body": body}
        )
        self.wfile.write(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\nok")
        self.close_connection = True

    def log_message(self, *args):
        pass


def send(request):
    started = time.monotonic()
    connection = http.client.HTTPConnection("127.0.0.1", PORT, timeout=8)
    try:
        body = request.get("body")
        connection.request(
            request["method"],
            request["path"],
            body=None if body is None else body.encode("utf-8"),
            headers=request.get("headers", {}),
        )
        response = connection.getresponse()
        data = response.read(LIMIT + 1)
        headers = {}
        for name, value in response.getheaders():
            name = name.lower()
            join = "\n" if name == "set-cookie" else ", "
            headers[name] = headers[name] + join + value if name in headers else value
        return {
            "response": {
                "status": response.status,
                "headers": headers,
                "body": data[:LIMIT].decode("utf-8", "replace"),
                "truncated": len(data) > LIMIT,
                "duration_ms": int((time.monotonic() - started) * 1000),
            }
        }
    except TimeoutError:
        return {"error": "timeout"}
    except (OSError, ValueError, http.client.HTTPException) as error:
        return {"error": str(error) or type(error).__name__}
    finally:
        connection.close()


def reply(message):
    sys.stdout.write(json.dumps(message) + "\n")
    sys.stdout.flush()


listener = ThreadingHTTPServer(("127.0.0.1", 9000), Listener)
threading.Thread(target=listener.serve_forever, daemon=True).start()
# Wait for the app before saying the relay is ready.
while True:
    try:
        socket.create_connection(("127.0.0.1", PORT), timeout=1).close()
        break
    except OSError:
        time.sleep(0.1)
reply({"ready": True})
for line in sys.stdin:
    command = json.loads(line)
    if command.get("callbacks"):
        taken, callbacks[:] = callbacks[:], []
        reply({"id": command["id"], "callbacks": taken})
    else:
        reply({"id": command["id"], **send(command["request"])})
