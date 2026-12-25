"""vinoPop's AI actions from a terminal, with no popup, tray or GTK:

    vinopop summarize "some text"
    git diff | vinopop explain
    vinopop translate --to German < notes.txt
    vinopop ocr screenshot.png

The answer goes to stdout, and progress and warnings to stderr, so it can be
piped. This is all of `vinopop` where install.sh --no-gui put it.
"""

from __future__ import annotations

import argparse
import contextlib
import sys
from collections.abc import Callable
from pathlib import Path
from typing import TextIO

from core.version import __version__

TEXT_COMMANDS = {
    "summarize": "Summarize text in a few sentences",
    "rewrite": "Rewrite text so it reads clearly",
    "explain": "Explain text, code or a command in plain language",
    "translate": "Translate text",
}
IMAGE_COMMANDS = {
    "describe": "Write alt text for an image",
    "ocr": "Print the text in an image",
}
COMMANDS = (*TEXT_COMMANDS, *IMAGE_COMMANDS)

FAILED, USAGE, INTERRUPTED = 1, 2, 130


def _status(msg: str) -> None:
    print(msg, file=sys.stderr)


def _parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="vinopop",
        description="Offline AI on text and images, from the terminal.",
        epilog="vinopop --doctor checks the AI packages, devices and model.",
    )
    parser.add_argument("--version", action="version", version=f"vinopop {__version__}")
    commands = parser.add_subparsers(dest="command", metavar="COMMAND")
    for name, summary in TEXT_COMMANDS.items():
        sub = commands.add_parser(name, help=summary, description=summary)
        sub.add_argument("text", nargs="*", help="the text; without it, or with -, stdin is read")
        if name == "translate":
            sub.add_argument(
                "--to", default="English", metavar="LANGUAGE", help="in English (default: English)"
            )
    for name, summary in IMAGE_COMMANDS.items():
        sub = commands.add_parser(name, help=summary, description=summary)
        sub.add_argument("image", type=Path)
    for name in COMMANDS:
        if name != "ocr":
            commands.choices[name].add_argument(
                "--download",
                action="store_true",
                help="download the model without asking, if it isn't here yet",
            )
    return parser


def _read_text(words: list[str]) -> str:
    if words and words != ["-"]:
        return " ".join(words)
    if sys.stdin.isatty():
        _status("Reading from the terminal; Ctrl+D ends the text.")
    return sys.stdin.read()


def _may_download(agreed: bool) -> bool:
    """Whether the model is here, or the user agrees to several GB of it. With
    no terminal to ask on, only --download agrees (pinned by
    `tests/test_ai_cli.py::test_nothing_downloads_without_a_yes`)."""
    from . import models

    model = models.llm_model()
    if agreed or models.is_downloaded(model):
        return True
    if not (sys.stdin.isatty() and sys.stderr.isatty()):
        _status(f"{model.label} isn't downloaded yet ({model.size}). Add --download to get it.")
        return False
    print(f"Download {model.label} ({model.size})? [y/N] ", end="", file=sys.stderr, flush=True)
    return sys.stdin.readline().strip().lower() in ("y", "yes")


def _ocr(image: Path) -> str:
    from . import ocr

    ok, reason = ocr.available()
    if not ok:
        raise RuntimeError(reason)
    return ocr.recognize(str(image))


def _ask_model(call: Callable) -> str:
    """The whole answer at once: one that restarts on another device would
    otherwise print its false start too."""
    from . import ai_worker

    answer = call(on_status=_status)
    warning = ai_worker._warning(answer)
    if warning:
        _status(warning)
    return answer.text


def _run(args: argparse.Namespace, out: TextIO) -> int:
    if args.command in IMAGE_COMMANDS and not args.image.is_file():
        _status(f"vinopop: no such file: {args.image}")
        return USAGE
    if args.command == "ocr":
        print(_ocr(args.image), file=out)
        return 0

    from . import available, install_hint

    if not available()[0]:
        _status(f"vinopop: the AI packages aren't installed. Run: {install_hint()}")
        return FAILED
    if args.command == "describe":
        if not _may_download(args.download):
            return FAILED
        text = _ocr(args.image)
        from . import llm

        print(_ask_model(lambda **kw: llm.describe(str(args.image), text, **kw)), file=out)
        return 0

    # Asked first: once a piped text is read there is no stdin left to ask on.
    if not _may_download(args.download):
        return FAILED
    text = _read_text(args.text)
    if not text.strip():
        _status("vinopop: no text given")
        return USAGE
    from . import llm

    lang = getattr(args, "to", "English")
    print(_ask_model(lambda **kw: llm.run(args.command, text, lang=lang, **kw)), file=out)
    return 0


def main(argv: list[str]) -> int:
    parser = _parser()
    args = parser.parse_args(argv)
    out = sys.stdout
    if args.command is None:
        parser.print_help(sys.stderr)
        return USAGE
    try:
        # The modules under here print their own notes, which aren't the answer
        # (pinned by `tests/test_ai_cli.py::test_a_modules_own_print_stays_off_stdout`).
        with contextlib.redirect_stdout(sys.stderr):
            return _run(args, out)
    except KeyboardInterrupt:
        return INTERRUPTED
    except Exception as exc:  # noqa: BLE001 - one line for the user, not a traceback
        _status(f"vinopop: {exc}")
        return FAILED
