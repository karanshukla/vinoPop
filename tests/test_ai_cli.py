"""The terminal commands: what goes to stdout, exit codes, and when a download may start."""

import io
import os
import subprocess
import sys
from pathlib import Path

import pytest

import vino_ai
from vino_ai import cli, llm, models, ocr

REPO = Path(__file__).resolve().parent.parent


@pytest.fixture
def model(monkeypatch):
    """A downloaded model that answers with what it was asked."""
    calls = []

    def run(task, text, *, lang, on_status):
        on_status("Loading model…")
        calls.append((task, text, lang))
        return llm.Answer(f"<{task}>")

    monkeypatch.setattr(vino_ai, "available", lambda: (True, ""))
    monkeypatch.setattr(models, "is_downloaded", lambda _m: True)
    monkeypatch.setattr(llm, "run", run)
    return calls


@pytest.mark.parametrize("task", ["summarize", "rewrite", "explain"])
def test_the_answer_is_all_of_stdout(model, capsys, task):
    assert cli.main([task, "some", "text"]) == 0
    out, err = capsys.readouterr()
    assert out == f"<{task}>\n"
    assert "Loading model" in err
    assert model == [(task, "some text", "English")]


def test_a_modules_own_print_stays_off_stdout(model, monkeypatch, capsys):
    def chatty(*_args, **_kw):
        print("[settings] created")
        return llm.Answer("answer")

    monkeypatch.setattr(llm, "run", chatty)
    assert cli.main(["explain", "x"]) == 0
    out, err = capsys.readouterr()
    assert out == "answer\n" and "[settings]" in err


@pytest.mark.parametrize("args", [[], ["-"]])
def test_text_comes_from_stdin(model, monkeypatch, args):
    monkeypatch.setattr(sys, "stdin", io.StringIO("piped\ntext"))
    assert cli.main(["explain", *args]) == 0
    assert model[0][1] == "piped\ntext"


def test_translate_takes_a_language(model):
    assert cli.main(["translate", "--to", "German", "hello"]) == 0
    assert model == [("translate", "hello", "German")]


def test_a_cut_answer_is_warned_about_on_stderr(model, monkeypatch, capsys):
    monkeypatch.setattr(llm, "run", lambda *_a, **_kw: llm.Answer("half", hit_max_new_tokens=True))
    assert cli.main(["rewrite", "x"]) == 0
    out, err = capsys.readouterr()
    assert out == "half\n" and "incomplete" in err


def test_no_text_is_a_usage_error(model, monkeypatch):
    monkeypatch.setattr(sys, "stdin", io.StringIO(" \n"))
    assert cli.main(["explain"]) == cli.USAGE
    assert model == []


def test_nothing_downloads_without_a_yes(model, monkeypatch, capsys):
    monkeypatch.setattr(models, "is_downloaded", lambda _m: False)
    monkeypatch.setattr(sys, "stdin", io.StringIO("text"))
    assert cli.main(["explain", "x"]) == cli.FAILED
    assert model == [] and "--download" in capsys.readouterr().err
    assert cli.main(["explain", "--download", "x"]) == 0


def test_missing_packages_and_failures_are_one_line(model, monkeypatch, capsys):
    def broken(*_args, **_kw):
        raise RuntimeError("no device")

    monkeypatch.setattr(llm, "run", broken)
    assert cli.main(["explain", "x"]) == cli.FAILED
    assert capsys.readouterr().err == "vinopop: no device\n"
    monkeypatch.setattr(vino_ai, "available", lambda: (False, "missing"))
    assert cli.main(["explain", "x"]) == cli.FAILED
    assert "requirements-ai.txt" in capsys.readouterr().err


def test_ocr_needs_no_model(monkeypatch, capsys, tmp_path):
    image = tmp_path / "a.png"
    image.touch()
    monkeypatch.setattr(models, "is_downloaded", lambda _m: False)
    monkeypatch.setattr(ocr, "available", lambda: (True, ""))
    monkeypatch.setattr(ocr, "recognize", lambda path: f"text in {Path(path).name}")
    assert cli.main(["ocr", str(image)]) == 0
    assert capsys.readouterr().out == "text in a.png\n"
    assert cli.main(["ocr", str(tmp_path / "none.png")]) == cli.USAGE


def _vinopop(*args, **env):
    return subprocess.run(
        [sys.executable, str(REPO / "vinopop"), *args],
        env={**os.environ, **env},
        stdin=subprocess.DEVNULL,
        capture_output=True,
        text=True,
    )


def test_the_launcher_reaches_the_commands_without_gtk():
    done = _vinopop("explain", "--help", DISPLAY="", WAYLAND_DISPLAY="")
    assert done.returncode == 0 and "stdin" in done.stdout


def test_a_no_gui_install_lists_its_commands_instead_of_starting_the_popup():
    done = _vinopop(VINOPOP_NO_GUI="1")
    assert done.returncode == cli.USAGE
    assert all(command in done.stderr for command in cli.COMMANDS)
    assert _vinopop("--version", VINOPOP_NO_GUI="1").stdout.startswith("vinopop ")
