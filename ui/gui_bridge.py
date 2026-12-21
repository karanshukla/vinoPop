"""Subprocess & JSON-lines IPC bridge from Python vinoPop to Rust `vinopop-gui` (VinoUI)."""

from __future__ import annotations

import json
import logging
import os
import shutil
import subprocess
import sys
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
    xdg_bin = Path(os.environ.get("XDG_BIN_HOME") or (Path.home() / ".local" / "bin"))
    for rel in (
        _REPO_ROOT / "bin" / "vinopop-gui",
        _REPO_ROOT / "gui" / "target" / "release" / "vinopop-gui",
        _REPO_ROOT / "gui" / "target" / "debug" / "vinopop-gui",
        xdg_bin / "vinopop-gui",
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
    if sys.executable:
        env.setdefault("VINOPOP_PYTHON", sys.executable)
    repo_bin = _REPO_ROOT / "vinopop"
    if repo_bin.is_file() and os.access(repo_bin, os.X_OK):
        env.setdefault("VINOPOP_BIN", str(repo_bin))
    if floating and env.get("WAYLAND_DISPLAY") and env.get("DISPLAY"):
        # A Wayland toplevel can neither place itself at (x, y) nor hide, so
        # floating bars run on XWayland. winit 0.29+ ignores
        # WINIT_UNIX_BACKEND and picks Wayland whenever WAYLAND_DISPLAY is set
        # (pinned by `tests/test_settings_gui.py::test_floating_windows_run_on_xwayland`).
        env.pop("WAYLAND_DISPLAY")
    return env


def reap(proc: subprocess.Popen[str], timeout: float = 5.0) -> None:
    """Collect an exited `vinopop-gui`, terminating it if it hangs past timeout."""
    try:
        proc.wait(timeout=timeout)
    except subprocess.TimeoutExpired:
        try:
            proc.kill()
            proc.wait(timeout=2.0)
        except Exception:
            pass


def spawn_window(
    args: list[str],
    *,
    floating: bool = False,
    stdin_text: str | None = None,
) -> subprocess.Popen[str] | None:
    """Launch a non-blocking `vinopop-gui` window. Its stderr goes to the
    daemon's, so a window that fails says why in the log."""
    cmd = [find_gui_binary(), *args]
    try:
        proc = subprocess.Popen(
            cmd,
            env=gui_env(floating=floating),
            stdin=subprocess.PIPE if stdin_text is not None else subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            text=True,
        )
    except OSError as exc:
        log.error("failed to launch %s: %s", cmd, exc)
        return None
    if stdin_text is not None and proc.stdin is not None:

        def _feed_and_wait() -> None:
            if proc.stdin is not None:
                try:
                    proc.stdin.write(stdin_text)
                    proc.stdin.close()
                except OSError:
                    pass
            proc.wait()

        threading.Thread(
            target=_feed_and_wait,
            daemon=True,
            name=f"vinopop-gui-{args[0] if args else 'settings'}",
        ).start()
    else:
        threading.Thread(
            target=proc.wait, daemon=True, name=f"vinopop-gui-{args[0] if args else 'settings'}"
        ).start()
    return proc


def run_dialog(
    args: list[str],
    payload: dict[str, Any] | None = None,
    *,
    floating: bool = False,
    raise_on_error: bool = False,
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
        if raise_on_error:
            raise RuntimeError(f"failed to run {cmd[0]}: {exc}") from exc
        return None
    if proc.returncode != 0:
        err = proc.stderr.strip() or f"exit status {proc.returncode}"
        log.warning("vinopop-gui %s exited %d: %s", args, proc.returncode, err)
        if raise_on_error:
            raise RuntimeError(f"vinopop-gui {args[0] if args else ''} failed: {err}")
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
            # Not floating=True: the popup picks wlr-layer-shell itself, and
            # falls back to XWayland when the compositor has none.
            self._proc = subprocess.Popen(
                cmd,
                stdin=subprocess.PIPE,
                stdout=subprocess.PIPE,
                text=True,
                bufsize=1,
                env=gui_env(),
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
        # A frontend that died can't say its bar is gone (pinned by
        # `tests/test_settings_gui.py::test_a_dead_popup_process_counts_as_hidden`)
        if self._proc in (proc, None) and self._on_hidden is not None:
            self._on_hidden()
        reap(proc)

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
                dead = self._proc
                self._proc = None
                try:
                    if dead.stdin is not None:
                        dead.stdin.close()
                except OSError:
                    pass
                threading.Thread(target=reap, args=(dead, 2.0), daemon=True).start()
                return False

    def close(self) -> None:
        proc: subprocess.Popen[str] | None = None
        with self._lock:
            if self._proc is not None and self._proc.poll() is None:
                proc = self._proc
                try:
                    if proc.stdin:
                        proc.stdin.write(json.dumps({"cmd": "quit"}) + "\n")
                        proc.stdin.flush()
                        proc.stdin.close()
                except OSError:
                    pass
            self._proc = None
        if proc is not None:
            reap(proc, timeout=2.0)
