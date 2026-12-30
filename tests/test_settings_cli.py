"""`vinopop settings`: read, set and reset, and what it refuses."""

import json
import os
import subprocess
import sys
from pathlib import Path

import pytest

from core import remote, settings_cli
from core.settings import DEFAULTS, Settings

REPO = Path(__file__).resolve().parent.parent


@pytest.fixture
def store(tmp_path, monkeypatch):
    """settings.json in tmp_path, and the actions sent to a running vinoPop."""
    path = tmp_path / "settings.json"
    sent: list[str] = []
    monkeypatch.setattr(settings_cli, "Settings", lambda: Settings(path))
    monkeypatch.setattr(remote, "send", lambda action: sent.append(action) or 0)
    return path, sent


def test_reading_prints_the_value_alone_and_writes_nothing(store, capsys):
    path, sent = store
    assert settings_cli.main(["theme"]) == 0
    assert capsys.readouterr().out == "system\n"
    assert not path.exists() and sent == []


def test_the_list_has_every_setting_and_marks_the_changed(store, capsys):
    assert settings_cli.main(["popup_text_labels", "on"]) == 0
    capsys.readouterr()
    assert settings_cli.main([]) == 0
    lines = capsys.readouterr().out.splitlines()
    assert [line.split(" = ")[0] for line in lines] == list(DEFAULTS)
    assert [line for line in lines if "(default" in line] == [
        "popup_text_labels = on  (default: off)"
    ]


@pytest.mark.parametrize(
    ("key", "text", "value"),
    [
        ("theme", "light", "light"),
        ("show_on_selection", "off", False),
        ("popup_button_size", "26", 26),
        ("ai_idle_unload_minutes", "10", 10.0),
        ("disabled_plugins", '["qr"]', ["qr"]),
        ("snippet_variables", '{"name": "K"}', {"name": "K"}),
    ],
)
def test_set_stores_the_settings_own_type_and_tells_the_running_app(store, key, text, value):
    path, sent = store
    assert settings_cli.main([key, text]) == 0
    stored = json.loads(path.read_text())[key]
    assert stored == value and type(stored) is type(value)
    assert sent == ["reload-settings"]


def test_reset_drops_the_key_from_the_file(store):
    path, _ = store
    settings_cli.main(["theme", "light"])
    assert settings_cli.main(["theme", "--reset"]) == 0
    assert "theme" not in json.loads(path.read_text())


@pytest.mark.parametrize(
    "args",
    [
        ["no_such_key"],
        ["show_on_selection", "maybe"],
        ["popup_button_size", "big"],
        ["popup_button_size", "2.5"],
        ["popup_button_size", "true"],
        ["ai_idle_unload_minutes", "NaN"],
        ["disabled_plugins", "qr"],
    ],
)
def test_a_wrong_key_or_value_is_refused_and_nothing_saved(store, capsys, args):
    path, sent = store
    assert settings_cli.main(args) == settings_cli.USAGE
    assert args[0] in capsys.readouterr().err
    assert not path.exists() and sent == []


def test_the_launcher_runs_it_without_a_display():
    done = subprocess.run(
        [sys.executable, str(REPO / "vinopop"), "settings", "hotkey"],
        env={**os.environ, "DISPLAY": "", "WAYLAND_DISPLAY": ""},
        capture_output=True,
        text=True,
    )
    assert (done.returncode, done.stdout) == (0, "super+shift+y\n"), done.stderr
