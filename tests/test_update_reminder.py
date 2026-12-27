"""core/update_reminder.py: one check a day, one notice and one try a release."""

import fcntl
import json
import time

import pytest

from core import update_reminder as reminder


class GitHub:
    def __init__(self, tag="v2.0.0"):
        self.tag, self.asked = tag, 0

    def __call__(self):
        self.asked += 1
        if self.tag is None:
            raise RuntimeError("offline")
        return self.tag, "### Added\n- A thing"


@pytest.fixture
def state(tmp_path):
    return tmp_path / "vinopilot" / "vinopop-update.json"


def test_github_is_asked_once_a_day(state):
    github = GitHub()
    assert reminder.look("1.0.0", github, state) == "v2.0.0"
    assert reminder.look("1.0.0", github, state) == "v2.0.0"
    assert github.asked == 1
    saved = json.loads(state.read_text())
    saved["checked"] -= reminder.DAY_SECONDS
    state.write_text(json.dumps(saved))
    reminder.look("1.0.0", github, state)
    assert github.asked == 2


def test_a_build_from_source_never_asks(state):
    github = GitHub()
    assert reminder.look("dev", github, state) is None
    assert github.asked == 0
    assert not state.exists()


def test_a_failed_check_is_quiet_and_waits_a_day(state):
    github = GitHub(None)
    assert reminder.look("1.0.0", github, state) is None
    assert reminder.look("1.0.0", github, state) is None
    assert github.asked == 1


def test_nothing_is_asked_when_the_check_cant_be_remembered(tmp_path):
    (tmp_path / "file").write_text("")
    github = GitHub()
    assert reminder.look("1.0.0", github, tmp_path / "file" / "update.json") is None
    assert github.asked == 0


def test_an_installed_release_is_not_offered_again(state):
    assert reminder.look("2.0.0", GitHub(), state) is None


def test_the_file_is_the_one_vino_ui_reads(state):
    reminder.look("1.0.0", GitHub(), state)
    reminder.first("notified", "v2.0.0", state)
    saved = json.loads(state.read_text())
    assert abs(saved.pop("checked") - time.time()) < 60
    assert saved == {"latest": "v2.0.0", "notes": "### Added\n- A thing", "notified": "v2.0.0"}


def test_each_release_is_announced_and_tried_once(state):
    for what in ("notified", "tried"):
        assert reminder.first(what, "v2.0.0", state)
        assert not reminder.first(what, "v2.0.0", state)
        assert reminder.first(what, "v2.1.0", state)


def test_the_daemon_and_the_window_never_install_at_once(state, tmp_path):
    ran = tmp_path / "ran"
    upgrade = tmp_path / "vinopop-upgrade"
    upgrade.write_text(f"#!/bin/sh\ntouch {ran}\n")
    upgrade.chmod(0o755)
    state.parent.mkdir()
    with state.with_suffix(".lock").open("w") as held:
        fcntl.flock(held, fcntl.LOCK_EX)
        with pytest.raises(RuntimeError, match="already"):
            reminder.install("v2.0.0", upgrade, state)
        assert not ran.exists()
    reminder.install("v2.0.0", upgrade, state)
    assert ran.exists()
