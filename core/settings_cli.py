"""`vinopop settings [KEY [VALUE | --reset]]`: settings.json from a terminal,
for a dotfiles script or over SSH. docs/how-it-works.md#settings lists the keys."""

from __future__ import annotations

import argparse
import contextlib
import json
import sys
from typing import Any, TextIO

from core import remote
from core.settings import DEFAULTS, Settings

USAGE = 2
_SWITCH = {"on": True, "true": True, "off": False, "false": False}


def _parse(key: str, text: str) -> Any:
    """`text` as the type `key` has by default; ValueError says what it takes."""
    default = DEFAULTS[key]
    if isinstance(default, bool):
        if text.lower() not in _SWITCH:
            raise ValueError(f"{key} takes on or off")
        return _SWITCH[text.lower()]
    if isinstance(default, str):
        return text
    kinds: tuple[type, ...] = (int, float) if isinstance(default, float) else (type(default),)
    what = {int: "a whole number", float: "a number", list: "a JSON list", dict: "a JSON object"}
    try:
        value = json.loads(text, parse_constant=lambda name: name)
    except ValueError:
        value = None
    if not isinstance(value, kinds) or isinstance(value, bool):
        raise ValueError(f"{key} takes {what[type(default)]}")
    return float(value) if isinstance(default, float) else value


def _show(value: Any) -> str:
    if isinstance(value, bool):
        return "on" if value else "off"
    return value if isinstance(value, str) else json.dumps(value, ensure_ascii=False)


def _save(settings: Settings) -> None:
    settings.save()
    # A vinoPop that isn't running reads the file when it starts.
    with contextlib.redirect_stderr(None):
        remote.send("reload-settings")


def _run(args: argparse.Namespace, out: TextIO) -> int:
    settings = Settings()
    if args.key is None:
        for key, default in DEFAULTS.items():
            value = settings.get(key)
            mark = "" if value == default else f"  (default: {_show(default)})"
            print(f"{key} = {_show(value)}{mark}", file=out)
        return 0
    if args.key not in DEFAULTS:
        print(f"vinopop: no setting called {args.key}", file=sys.stderr)
        return USAGE
    if args.value is None and not args.reset:
        print(_show(settings.get(args.key)), file=out)
        return 0
    try:
        value = None if args.reset else _parse(args.key, args.value)
    except ValueError as exc:
        print(f"vinopop: {exc}", file=sys.stderr)
        return USAGE
    settings.ensure_written()
    if args.reset:
        settings.unset(args.key)
    else:
        settings.set(args.key, value)
    _save(settings)
    return 0


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(
        prog="vinopop settings",
        description="List the settings, or read or change one. A running vinoPop picks it up.",
    )
    parser.add_argument("key", nargs="?", metavar="KEY", help="print this setting")
    change = parser.add_mutually_exclusive_group()
    change.add_argument("value", nargs="?", metavar="VALUE", help="and set it to this")
    change.add_argument("--reset", action="store_true", help="put KEY back to its default")
    args = parser.parse_args(argv)
    if args.reset and args.key is None:
        parser.error("--reset needs a KEY")
    # core.settings prints its notes, which aren't a setting's value.
    out = sys.stdout
    with contextlib.redirect_stdout(sys.stderr):
        return _run(args, out)
