"""Scope registry.

Loads ``scope.yaml`` into a :class:`Scope` object that describes every target the
engine is permitted to touch and the networks those targets must live within.

The scope is deliberately data-only: it answers "is this target declared, and does
it live in an allowed network?" The *decision* to allow or refuse an action lives
in :mod:`core.safety`, which consults this registry. Keeping the two separate means
the enforcement path has a single, testable choke point.
"""

from __future__ import annotations

import ipaddress
from dataclasses import dataclass, field
from pathlib import Path

import yaml

# Ranges considered "lab-safe" by default. Anything outside these is treated as
# public/internet-routable and refused unless the scope explicitly opts in via
# ``allow_public: true`` (which requires written authorization for real targets).
_PRIVATE_NETWORKS = [
    ipaddress.ip_network("10.0.0.0/8"),
    ipaddress.ip_network("172.16.0.0/12"),
    ipaddress.ip_network("192.168.0.0/16"),
    ipaddress.ip_network("127.0.0.0/8"),
    ipaddress.ip_network("169.254.0.0/16"),  # link-local
]


class ScopeError(Exception):
    """Raised when a scope file is malformed or a target is out of scope."""


@dataclass(frozen=True)
class Target:
    name: str
    address: str
    kind: str = "host"
    notes: str = ""

    @property
    def ip(self) -> ipaddress._BaseAddress:
        return ipaddress.ip_address(self.address)


@dataclass
class Scope:
    allow_public: bool = False
    allowed_networks: list[ipaddress._BaseNetwork] = field(default_factory=list)
    targets: list[Target] = field(default_factory=list)

    # ---- loading ---------------------------------------------------------

    @classmethod
    def load(cls, path: str | Path) -> "Scope":
        path = Path(path)
        if not path.exists():
            raise ScopeError(f"scope file not found: {path}")
        data = yaml.safe_load(path.read_text()) or {}
        return cls.from_dict(data)

    @classmethod
    def from_dict(cls, data: dict) -> "Scope":
        try:
            networks = [
                ipaddress.ip_network(n, strict=False)
                for n in data.get("allowed_networks", [])
            ]
        except ValueError as exc:
            raise ScopeError(f"invalid CIDR in allowed_networks: {exc}") from exc

        targets: list[Target] = []
        for raw in data.get("targets", []):
            try:
                targets.append(
                    Target(
                        name=raw["name"],
                        address=raw["address"],
                        kind=raw.get("kind", "host"),
                        notes=raw.get("notes", ""),
                    )
                )
            except KeyError as exc:
                raise ScopeError(f"target missing required field {exc}") from exc
            except ValueError as exc:
                raise ScopeError(
                    f"target {raw.get('name')!r} has invalid address "
                    f"{raw.get('address')!r}: {exc}"
                ) from exc

        scope = cls(
            allow_public=bool(data.get("allow_public", False)),
            allowed_networks=networks,
            targets=targets,
        )
        scope._validate()
        return scope

    def _validate(self) -> None:
        """Fail fast if the scope file itself is unsafe or inconsistent."""
        for target in self.targets:
            if not self._in_allowed_network(target.ip):
                raise ScopeError(
                    f"target {target.name!r} ({target.address}) is not inside any "
                    f"allowed_network; refusing to load an inconsistent scope"
                )
            if not self.allow_public and not self._is_private(target.ip):
                raise ScopeError(
                    f"target {target.name!r} ({target.address}) is a public address "
                    f"but allow_public is false; refusing to load"
                )

    # ---- queries used by the safety layer --------------------------------

    def find(self, name_or_address: str) -> Target | None:
        for target in self.targets:
            if target.name == name_or_address or target.address == name_or_address:
                return target
        return None

    def _in_allowed_network(self, ip: ipaddress._BaseAddress) -> bool:
        return any(ip in net for net in self.allowed_networks)

    @staticmethod
    def _is_private(ip: ipaddress._BaseAddress) -> bool:
        return any(ip in net for net in _PRIVATE_NETWORKS)

    def is_ip_permitted(self, ip: ipaddress._BaseAddress) -> tuple[bool, str]:
        """Low-level check used by the guard. Returns (allowed, reason)."""
        if not self.allow_public and not self._is_private(ip):
            return False, f"{ip} is a public address and allow_public is false"
        if not self._in_allowed_network(ip):
            return False, f"{ip} is not inside any allowed_network"
        return True, "ip within allowed lab networks"
