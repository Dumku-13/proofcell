"""Append-only audit log.

Every scope decision and every module action is written here as a JSON line. The
log is append-only by convention (we only ever open in append mode) so a run leaves
a tamper-evident trail of exactly what was attempted and against what.
"""

from __future__ import annotations

import json
import os
import threading
from datetime import datetime, timezone
from pathlib import Path

_DEFAULT_LOG = Path(__file__).resolve().parent.parent / "audit.log"
_lock = threading.Lock()


def _now() -> str:
    return datetime.now(timezone.utc).isoformat()


class AuditLog:
    def __init__(self, path: str | Path | None = None) -> None:
        self.path = Path(path) if path else _DEFAULT_LOG

    def record(self, event: str, **fields) -> dict:
        """Append one structured event and return the written record."""
        record = {"ts": _now(), "event": event, "pid": os.getpid(), **fields}
        line = json.dumps(record, default=str)
        with _lock:
            with self.path.open("a", encoding="utf-8") as fh:
                fh.write(line + "\n")
        return record


# Module-level default instance for convenience.
default_log = AuditLog()


def record(event: str, **fields) -> dict:
    return default_log.record(event, **fields)
