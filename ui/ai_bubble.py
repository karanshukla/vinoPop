"""Floating AI Result Bubble bridged to `vinopop-gui ai-bubble` (VinoUI).

Zero GTK4/Adwaita/GDK dependencies. Streams status/tokens/warnings/done over
JSON-lines stdin and handles Copy/Replace/Language-change events from stdout.
"""

from __future__ import annotations

import json
import logging
import subprocess
import threading
from collections.abc import Callable
from typing import Any

from platform_backend import get_backend
from ui.gui_bridge import find_gui_binary, gui_env

log = logging.getLogger("vinopop.ai_bubble")


class _RunSink:
    """Generation-guarded sink passed to AI workers so stale runs ignore output."""

    def __init__(self, bubble: ResultBubble, gen: int) -> None:
        self._bubble = bubble
        self._gen = gen

    def push_status(self, text: str) -> None:
        if self._bubble._generation == self._gen:
            self._bubble.push_status(text)

    def push_token(self, token: str) -> None:
        if self._bubble._generation == self._gen:
            self._bubble.push_token(token)

    def push_warning(self, text: str) -> None:
        if self._bubble._generation == self._gen:
            self._bubble.push_warning(text)

    def push_done(self, error: str | None = None) -> None:
        if self._bubble._generation == self._gen:
            self._bubble.push_done(error=error)


class ResultBubble:
    """Streams AI results to a `vinopop-gui ai-bubble` subprocess."""

    def __init__(
        self,
        title: str,
        *,
        on_replace: Callable[[str], None] | None = None,
        languages: list[tuple[str, str]] | None = None,
        selected_lang: str | None = None,
        on_lang_change: Callable[[str, ResultBubble], None] | None = None,
    ) -> None:
        self._title = title
        self._on_replace = on_replace
        self._languages = languages or []
        self._selected_lang = selected_lang
        self._on_lang_change = on_lang_change
        self._generation = 0
        self._lock = threading.Lock()
        self._proc: subprocess.Popen[str] | None = None
        self.keep_open = False

    def start(self) -> None:
        try:
            px, py = get_backend().pointer_position()
        except Exception:
            px, py = 200, 200
        cmd = [find_gui_binary(), "ai-bubble"]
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
            log.error("failed to launch vinopop-gui ai-bubble: %s", exc)
            return

        self._send(
            {
                "cmd": "init",
                "title": self._title,
                "x": float(max(12, px - 220)),
                "y": float(max(12, py + 24)),
                "can_replace": self._on_replace is not None,
                "languages": [[c, n] for c, n in self._languages],
                "selected_lang": self._selected_lang,
            }
        )
        threading.Thread(
            target=self._read_events,
            args=(self._proc,),
            daemon=True,
            name="vinopop-bubble-events",
        ).start()

    def _send(self, msg: dict[str, Any]) -> None:
        with self._lock:
            if self._proc is None or self._proc.poll() is not None or self._proc.stdin is None:
                return
            try:
                self._proc.stdin.write(json.dumps(msg) + "\n")
                self._proc.stdin.flush()
            except OSError:
                pass

    def _read_events(self, proc: subprocess.Popen[str]) -> None:
        if proc.stdout is None:
            return
        for line in proc.stdout:
            line = line.strip()
            if not line:
                continue
            try:
                ev = json.loads(line)
            except ValueError:
                continue
            kind = ev.get("event")
            if kind == "copy":
                text = str(ev.get("text") or "")
                try:
                    get_backend().set_clipboard(text)
                except Exception:
                    pass
            elif kind == "replace" and self._on_replace is not None:
                text = str(ev.get("text") or "")
                threading.Thread(target=self._on_replace, args=(text,), daemon=True).start()
            elif kind == "lang_changed" and self._on_lang_change is not None:
                code = str(ev.get("code") or "")
                self._on_lang_change(code, self)
            elif kind == "closed":
                break

    def for_run(self) -> _RunSink:
        return _RunSink(self, self._generation)

    def restart(self, status: str = "Thinking…") -> _RunSink:
        self._generation += 1
        self._send({"cmd": "reset", "status": status})
        return _RunSink(self, self._generation)

    def push_status(self, text: str) -> None:
        self._send({"cmd": "status", "text": text})

    def push_token(self, token: str) -> None:
        self._send({"cmd": "token", "text": token})

    def push_warning(self, text: str) -> None:
        self._send({"cmd": "warn", "text": text})

    def push_done(self, error: str | None = None) -> None:
        self._send({"cmd": "done", "error": error})

    def close(self) -> None:
        self._send({"cmd": "close"})


def show(
    title: str,
    worker: Callable[[Any], None],
    *,
    header_widget_factory: Any = None,
    on_replace: Callable[[str], None] | None = None,
    languages: list[tuple[str, str]] | None = None,
    selected_lang: str | None = None,
    on_lang_change: Callable[[str, ResultBubble], None] | None = None,
) -> ResultBubble:
    """Open a VinoUI AI Result Bubble and run `worker(sink)` on a background thread."""
    del header_widget_factory  # Legacy GTK hook; VinoUI uses `languages`/`on_lang_change`.
    bubble = ResultBubble(
        title,
        on_replace=on_replace,
        languages=languages,
        selected_lang=selected_lang,
        on_lang_change=on_lang_change,
    )
    bubble.start()
    sink = bubble.for_run()
    threading.Thread(target=worker, args=(sink,), daemon=True, name="vinopop-ai-worker").start()
    return bubble
