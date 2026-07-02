"""Tests for the safety layer — the project's backbone.

These prove the guard refuses anything not explicitly in a lab-owned scope, and
that the kill switch halts all actions. Nothing else in the engine should be built
until these pass.
"""

from __future__ import annotations

import ipaddress

import pytest

from core.audit import AuditLog
from core.safety import Guard, OutOfScopeError, KillSwitchEngaged, kill_switch
from core.scope import Scope, ScopeError


LAB_SCOPE = {
    "allow_public": False,
    "allowed_networks": ["127.0.0.0/8", "10.13.37.0/24", "192.168.56.0/24"],
    "targets": [
        {"name": "dvwa", "address": "10.13.37.10", "kind": "web"},
        {"name": "metasploitable", "address": "192.168.56.101", "kind": "host"},
    ],
}


@pytest.fixture
def guard(tmp_path):
    kill_switch.reset()
    scope = Scope.from_dict(LAB_SCOPE)
    audit = AuditLog(tmp_path / "audit.log")
    return Guard(scope, audit)


# ---- allow cases -----------------------------------------------------------

def test_named_target_is_allowed(guard):
    resolved = guard.check("dvwa", action="scan", module="nmap")
    assert resolved.address == "10.13.37.10"


def test_raw_ip_inside_allowed_network_is_allowed(guard):
    resolved = guard.check("10.13.37.55", action="scan")
    assert resolved.address == "10.13.37.55"


# ---- deny cases (the important ones) --------------------------------------

def test_public_ip_is_refused(guard):
    # 8.8.8.8 is a real internet host — must never be actionable.
    with pytest.raises(OutOfScopeError):
        guard.check("8.8.8.8", action="scan")


def test_private_ip_outside_allowed_networks_is_refused(guard):
    # Private, but not in any declared allowed_network.
    with pytest.raises(OutOfScopeError):
        guard.check("172.16.5.5", action="scan")


def test_unknown_hostname_is_refused(guard):
    # Not a named target and not a literal IP -> refused, no DNS trickery.
    with pytest.raises(OutOfScopeError):
        guard.check("example.com", action="scan")


def test_undeclared_name_is_refused(guard):
    with pytest.raises(OutOfScopeError):
        guard.check("some-random-box", action="scan")


# ---- kill switch -----------------------------------------------------------

def test_kill_switch_refuses_everything(guard):
    kill_switch.engage()
    try:
        with pytest.raises(KillSwitchEngaged):
            guard.check("dvwa", action="scan")
    finally:
        kill_switch.reset()


def test_kill_switch_reset_restores_normal_operation(guard):
    kill_switch.engage()
    kill_switch.reset()
    resolved = guard.check("dvwa", action="scan")
    assert resolved.name == "dvwa"


# ---- audit trail -----------------------------------------------------------

def test_allow_and_deny_are_audited(tmp_path):
    kill_switch.reset()
    scope = Scope.from_dict(LAB_SCOPE)
    log_path = tmp_path / "audit.log"
    guard = Guard(scope, AuditLog(log_path))

    guard.check("dvwa", action="scan", module="nmap")
    with pytest.raises(OutOfScopeError):
        guard.check("8.8.8.8", action="scan", module="nmap")

    lines = log_path.read_text().strip().splitlines()
    assert any("guard.allow" in ln for ln in lines)
    assert any("guard.deny" in ln for ln in lines)


# ---- scope file validation -------------------------------------------------

def test_scope_rejects_public_target_when_allow_public_false():
    bad = {
        "allow_public": False,
        "allowed_networks": ["0.0.0.0/0"],
        "targets": [{"name": "evil", "address": "8.8.8.8"}],
    }
    with pytest.raises(ScopeError):
        Scope.from_dict(bad)


def test_scope_rejects_target_outside_allowed_networks():
    bad = {
        "allow_public": False,
        "allowed_networks": ["10.13.37.0/24"],
        "targets": [{"name": "stray", "address": "192.168.56.10"}],
    }
    with pytest.raises(ScopeError):
        Scope.from_dict(bad)
