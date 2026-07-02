"""Safety layer: the single choke point for every action against a target.

No engine module is allowed to touch a target without first calling :func:`guard`.
The guard:

  1. Resolves the requested target against the loaded :class:`~core.scope.Scope`.
  2. Refuses anything not declared in scope or outside the allowed lab networks.
  3. Refuses everything while the global kill switch is engaged.
  4. Writes the decision (allow or deny) to the append-only audit log.

This is intentionally the smallest, most heavily-tested piece of the project: if
it holds, the engine is structurally incapable of acting outside declared scope.
"""

from __future__ import annotations

import ipaddress
import threading

from .audit import AuditLog, default_log
from .scope import Scope, Target


class OutOfScopeError(Exception):
    """Raised when an action targets something outside the declared scope."""


class KillSwitchEngaged(Exception):
    """Raised when an action is attempted while the kill switch is on."""


class _KillSwitch:
    """Process-wide stop flag. When engaged, every guard() call is refused."""

    def __init__(self) -> None:
        self._event = threading.Event()

    def engage(self) -> None:
        self._event.set()

    def reset(self) -> None:
        self._event.clear()

    @property
    def engaged(self) -> bool:
        return self._event.is_set()


kill_switch = _KillSwitch()


class Guard:
    """Binds a scope + audit log together into a reusable enforcement gate."""

    def __init__(self, scope: Scope, audit: AuditLog | None = None) -> None:
        self.scope = scope
        self.audit = audit or default_log

    def check(self, target: str, *, action: str = "unspecified", module: str = "") -> Target:
        """Authorize an action against ``target`` or raise.

        ``target`` may be a name from scope.yaml or a raw IP/address string.
        Returns the resolved :class:`~core.scope.Target` on success.
        """
        if kill_switch.engaged:
            self.audit.record(
                "guard.deny", target=target, action=action, module=module,
                reason="kill switch engaged",
            )
            raise KillSwitchEngaged(f"kill switch engaged; refusing {action} on {target}")

        resolved = self.scope.find(target)
        address = resolved.address if resolved else target

        # The address must parse as an IP. We do not perform DNS resolution here:
        # the lab uses literal IPs, and refusing to resolve names keeps the guard
        # from being tricked by a name that resolves to an out-of-scope host.
        try:
            ip = ipaddress.ip_address(address)
        except ValueError:
            self.audit.record(
                "guard.deny", target=target, action=action, module=module,
                reason=f"{address!r} is not a literal IP and is not a named scope target",
            )
            raise OutOfScopeError(
                f"{target!r} does not resolve to a declared in-scope IP"
            )

        if resolved is None:
            # Not a named target: allow only if it falls within the network policy.
            permitted, reason = self.scope.is_ip_permitted(ip)
            if not permitted:
                self.audit.record(
                    "guard.deny", target=target, action=action, module=module,
                    reason=reason,
                )
                raise OutOfScopeError(f"refused {action} on {target}: {reason}")
            resolved = Target(name=str(ip), address=str(ip))

        permitted, reason = self.scope.is_ip_permitted(ip)
        if not permitted:
            self.audit.record(
                "guard.deny", target=target, action=action, module=module,
                reason=reason,
            )
            raise OutOfScopeError(f"refused {action} on {target}: {reason}")

        self.audit.record(
            "guard.allow", target=resolved.name, address=resolved.address,
            action=action, module=module,
        )
        return resolved
