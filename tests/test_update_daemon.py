"""The daemon's side of update reminders: opt-in, one notice, idle restarts."""

import types

import pytest

pytest.importorskip("gi")

from core import update, update_reminder


@pytest.fixture
def main_mod(monkeypatch):
    monkeypatch.setenv("GDK_BACKEND", "x11")
    import main

    return main


@pytest.fixture
def daemon(main_mod, monkeypatch):
    app = main_mod.App.__new__(main_mod.App)
    app.popup = types.SimpleNamespace(visible=False)
    app._remind_thread = None
    app.settings = {}
    app.restarts, app.notices, app.timers, app.installs = [], [], [], []
    app.restart = lambda: app.restarts.append(1)
    app.released = "v9.0.0"
    asked = set()
    monkeypatch.setattr(main_mod, "_notify", lambda *text: app.notices.append(text))
    monkeypatch.setattr(main_mod.loop, "timeout_add", lambda ms, fn: app.timers.append(fn))
    monkeypatch.setattr(main_mod.loop, "idle_add", lambda fn: fn())
    monkeypatch.setattr(update, "upgrade_command", lambda: "vinopop-upgrade")
    monkeypatch.setattr(update_reminder, "look", lambda current: app.released)
    monkeypatch.setattr(
        update_reminder, "install", lambda tag, upgrade: app.installs.append((tag, upgrade))
    )

    def first(what, tag):
        new = (what, tag) not in asked
        asked.add((what, tag))
        return new

    monkeypatch.setattr(update_reminder, "first", first)
    return app


def test_nothing_is_looked_for_until_it_is_turned_on(daemon):
    daemon._remind_of_updates()
    assert daemon._remind_thread is None
    daemon.settings = {"update_reminders": True}
    daemon._remind_of_updates()
    daemon._remind_thread.join(5)
    assert len(daemon.notices) == 1


def test_a_release_is_announced_once(daemon):
    for _ in range(3):
        daemon._look_for_update(auto=False)
    assert len(daemon.notices) == 1
    assert daemon.installs == [] and daemon.restarts == []


def test_an_automatic_update_restarts_quietly(daemon):
    daemon._look_for_update(auto=True)
    assert daemon.installs == [("v9.0.0", "vinopop-upgrade")]
    assert daemon.restarts == [1] and daemon.notices == []


def test_the_restart_waits_for_the_popup_to_close(daemon):
    daemon.popup.visible = True
    daemon._look_for_update(auto=True)
    assert daemon.restarts == []
    daemon.popup.visible = False
    daemon.timers.pop()()
    assert daemon.restarts == [1]


def test_a_failed_install_is_tried_once_then_left_to_the_user(daemon, monkeypatch):
    def fail(tag, upgrade):
        daemon.installs.append(tag)
        raise RuntimeError("Checksum mismatch")

    monkeypatch.setattr(update_reminder, "install", fail)
    for _ in range(3):
        daemon._look_for_update(auto=True)
    assert daemon.installs == ["v9.0.0"]
    assert len(daemon.notices) == 1 and daemon.restarts == []


def test_without_an_upgrade_command_it_only_reminds(daemon, monkeypatch):
    monkeypatch.setattr(update, "upgrade_command", lambda: None)
    daemon._look_for_update(auto=True)
    assert daemon.installs == [] and len(daemon.notices) == 1
