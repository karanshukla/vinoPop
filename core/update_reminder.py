"""The daily look for a newer release, while `update_reminders` is on.

Keeps what it knows in the file vino-ui's `update::Daily` keeps for the
settings window (karanshukla/vinoUserInterface, src/update.rs), so the two
share one check a day, and takes the same lock while installing.
"""

from __future__ import annotations

import fcntl
import json
import logging
import os
import time
from collections.abc import Callable
from pathlib import Path
from typing import Any

from core import update
from core.xdg_paths import STATE_HOME

log = logging.getLogger("vinopop.update")

STATE_FILE = STATE_HOME / "vinopilot" / "vinopop-update.json"
DAY_SECONDS = 24 * 60 * 60


def _read(path: Path) -> dict[str, Any]:
    try:
        state = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return {}
    return state if isinstance(state, dict) else {}


def _write(path: Path, state: dict[str, Any]) -> bool:
    new = path.with_suffix(f".{os.getpid()}.new")
    try:
        path.parent.mkdir(parents=True, exist_ok=True)
        new.write_text(json.dumps(state), encoding="utf-8")
        new.replace(path)
    except OSError:
        return False
    return True


def _due(state: dict[str, Any]) -> bool:
    checked = state.get("checked")
    if not isinstance(checked, int):
        return True
    return not 0 <= time.time() - checked < DAY_SECONDS


def look(
    current: str,
    fetch: Callable[[], tuple[str, str]] = update.fetch_latest,
    path: Path = STATE_FILE,
) -> str | None:
    """The release newer than `current`, asking GitHub if a day has passed.
    A build from source never asks. A failed check keeps the last answer and
    still waits a day, and one that can't be remembered isn't made."""
    if update.version_parts(current) is None:
        return None
    state = _read(path)
    if _due(state) and _write(path, state | {"checked": int(time.time())}):
        state = _read(path)
        try:
            state["latest"], state["notes"] = fetch()
        except RuntimeError as exc:
            log.info("update check: %s", exc)
        _write(path, state)
    latest = state.get("latest")
    if isinstance(latest, str) and update.is_newer(current, latest):
        return latest
    return None


def first(what: str, tag: str, path: Path = STATE_FILE) -> bool:
    """True the first time `what` (`notified`, `tried`) is asked about `tag`.
    False if that can't be remembered, rather than asking every hour."""
    state = _read(path)
    if state.get(what) == tag:
        return False
    state[what] = tag
    return _write(path, state)


def install(tag: str, upgrade: Path, path: Path = STATE_FILE) -> None:
    """`update.install`, unless the settings window is already installing."""
    with path.with_suffix(".lock").open("w") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except OSError as exc:
            raise RuntimeError("An update is already being installed.") from exc
        update.install(tag, upgrade)
