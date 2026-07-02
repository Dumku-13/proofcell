"""Shared data models used across the engine, API, and reporting.

Kept as plain dataclasses for now. When the Console/datastore lands (roadmap
phase 4) these map cleanly onto SQLModel tables with the same field names.
"""

from __future__ import annotations

import enum
import uuid
from dataclasses import dataclass, field
from datetime import datetime, timezone


class Severity(str, enum.Enum):
    INFO = "info"
    LOW = "low"
    MEDIUM = "medium"
    HIGH = "high"
    CRITICAL = "critical"


class Phase(str, enum.Enum):
    RECON = "recon"
    SCAN = "scan"
    ENUMERATE = "enumerate"
    EXPLOIT = "exploit"
    POST_EXPLOIT = "post_exploit"
    REPORT = "report"


def _uid() -> str:
    return uuid.uuid4().hex


def _now() -> datetime:
    return datetime.now(timezone.utc)


@dataclass
class Finding:
    """One normalized result produced by a module."""

    target: str
    module: str
    phase: Phase
    title: str
    severity: Severity = Severity.INFO
    technique: str = ""          # MITRE ATT&CK technique id, e.g. "T1046"
    evidence: str = ""
    id: str = field(default_factory=_uid)
    created_at: datetime = field(default_factory=_now)


@dataclass
class RunResult:
    """Aggregates everything produced during a single run."""

    profile: str
    id: str = field(default_factory=_uid)
    started_at: datetime = field(default_factory=_now)
    findings: list[Finding] = field(default_factory=list)

    def add(self, finding: Finding) -> None:
        self.findings.append(finding)
