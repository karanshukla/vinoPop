"""Subprocess & JSON-lines IPC bridge from Python vinoPop to Rust `vinopop-gui` (VinoUI)."""

from __future__ import annotations

import json
import logging
import os
import shutil
import subprocess
import threading
from collections.abc import Callable
from pathlib import Path
from typing import Any

log = logging.getLogger("vinopop.gui_bridge")

_REPO_ROOT = Path(__file__).resolve().parent.parent


def find_gui_binary() -> str:
    """Locate the compiled `vinopop-gui` VinoUI binary."""
    env_bin = (os.environ.get("VINOPOP_GUI") or "").strip()
    if env_bin:
        return env_bin
    for rel in (
        _REPO_ROOT / "gui" / "target" / "release" / "vinopop-gui",
        _REPO_ROOT / "gui" / "target" / "debug" / "vinopop-gui",
        Path.home() / ".local" / "bin" / "vinopop-gui",
    ):
        if rel.is_file() and os.access(rel, os.X_OK):
            return str(rel)
    found = shutil.which("vinopop-gui")
    return found or "vinopop-gui"


def gui_env(*, floating: bool = False) -> dict[str, str]:
    """Environment for `vinopop-gui`, enabling XWayland positioning for floating popups."""
    env = os.environ.copy()
    env.setdefault("VINOPOP_REPO_DIR", str(_REPO_ROOT))
    if (
        floating
        and not env.get("WINIT_UNIX_BACKEND")
        and env.get("WAYLAND_DISPLAY")
        and env.get("DISPLAY")
    ):
        # Wayland xdg_toplevel cannot place floating bars at arbitrary (x, y);
        # XWayland allows exact cursor/selection anchoring.
        env["WINIT_UNIX_BACKEND"] = "x11"
    return env


def spawn_window(args: list[str], *, floating: bool = False) -> subprocess.Popen[str] | None:
    """Launch a non-blocking `vinopop-gui` window."""
    cmd = [find_gui_binary(), *args]
    try:
        return subprocess.Popen(
            cmd,
            env=gui_env(floating=floating),
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            text=True,
        )
    except OSError as exc:
        log.error("failed to launch %s: %s", cmd, exc)
        return None


def run_dialog(
    args: list[str],
    payload: dict[str, Any] | None = None,
    *,
    floating: bool = False,
) -> dict[str, Any] | None:
    """Run a modal `vinopop-gui` dialog, sending JSON on stdin and reading JSON from stdout."""
    cmd = [find_gui_binary(), *args]
    stdin_text = json.dumps(payload) if payload is not None else ""
    try:
        proc = subprocess.run(
            cmd,
            input=stdin_text,
            capture_output=True,
            text=True,
            env=gui_env(floating=floating),
            check=False,
        )
    except OSError as exc:
        log.error("failed to run %s: %s", cmd, exc)
        return None
    for line in proc.stdout.splitlines():
        line = line.strip()
        if not line:
            continue
        try:
            parsed = json.loads(line)
            if isinstance(parsed, dict):
                return parsed
        except ValueError:
            continue
    return None


class PersistentPopupClient:
    """Keeps a warm `vinopop-gui popup --serve` process and exchanges JSON-lines."""

    def __init__(
        self,
        on_invoke: Callable[[str, bool], None],
        on_open_plugin_order: Callable[[], None] | None = None,
        on_hidden: Callable[[], None] | None = None,
    ) -> None:
        self._on_invoke = on_invoke
        self._on_open_plugin_order = on_open_plugin_order
        self._on_hidden = on_hidden
        self._proc: subprocess.Popen[str] | None = None
        self._lock = threading.Lock()

    def _ensure_started(self) -> bool:
        if self._proc is not None and self._proc.poll() is None:
            return True
        cmd = [find_gui_binary(), "popup", "--serve"]
        try:
            self._proc = subprocess.Popen(
                cmd,
                stdin=subprocess.PIPE,
                stdout=subprocess.PIPE,
                stderr=subprocess.DEVNULL,
                text=True,
                bufsize=1,
                env=gui_env(floating=True),
            )
        except OSError as exc:
            log.error("failed to start vinopop-gui popup --serve: %s", exc)
            self._proc = None
            return False
        threading.Thread(
            target=self._read_loop,
            args=(self._proc,),
            daemon=True,
            name="vinopop-popup-ipc",
        ).start()
        return True

    def _read_loop(self, proc: subprocess.Popen[str]) -> None:
        if proc.stdout is None:
            return
        for line in proc.stdout:
            line = line.strip()
            if not line:
                continue
            try:
                msg = json.loads(line)
            except ValueError:
                continue
            ev = msg.get("event")
            if ev == "invoke":
                self._on_invoke(str(msg.get("id") or ""), bool(msg.get("force_copy", False)))
            elif ev == "open_plugin_order" and self._on_open_plugin_order is not None:
                self._on_open_plugin_order()
            elif ev == "hidden" and self._on_hidden is not None:
                self._on_hidden()

    def send(self, command: dict[str, Any]) -> bool:
        with self._lock:
            if not self._ensure_started():
                return False
            if self._proc is None or self._proc.stdin is None:
                return False
            try:
                self._proc.stdin.write(json.dumps(command) + "\n")
                self._proc.stdin.flush()
                return True
            except OSError as exc:
                log.warning("popup IPC write failed: %s", exc)
                self._proc = None
                return False

    def close(self) -> None:
        with self._lock:
            if self._proc is not None and self._proc.poll() is None:
                try:
                    if self._proc.stdin:
                        self._proc.stdin.write(json.dumps({"cmd": "quit"}) + "\n")
                        self._proc.stdin.flush()
                        self._proc.stdin.close()
                except OSError:
                    pass
                self._proc = None
