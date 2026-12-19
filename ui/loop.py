"""Daemon event loop for vinoPop (no GTK4/Adwaita).

Uses GLib.MainLoop when PyGObject's GLib is available so D-Bus (`Gio`) and
AT-SPI callbacks integrate cleanly, and falls back to a pure-Python queue/timer
loop otherwise. Never imports Gtk, Gdk, or Adw.
"""

from __future__ import annotations

import itertools
import queue
import signal
import threading
import time
from collections.abc import Callable
from typing import Any

_SOURCE_ID_COUNTER = itertools.count(1)

try:
    from gi.repository import GLib as _GLib
except Exception:
    _GLib = None


class _FallbackLoop:
    def __init__(self) -> None:
        self._q: queue.Queue[tuple[Callable[..., Any], tuple[Any, ...]]] = queue.Queue()
        self._timers: dict[int, tuple[float, float, Callable[..., Any], tuple[Any, ...]]] = {}
        self._lock = threading.Lock()
        self._running = False

    def idle_add(self, fn: Callable[..., Any], *args: Any) -> int:
        sid = next(_SOURCE_ID_COUNTER)
        self._q.put((fn, args))
        return sid

    def timeout_add(self, interval_ms: int, fn: Callable[..., Any], *args: Any) -> int:
        sid = next(_SOURCE_ID_COUNTER)
        interval_s = max(0.001, interval_ms / 1000.0)
        with self._lock:
            self._timers[sid] = (time.monotonic() + interval_s, interval_s, fn, args)
        return sid

    def source_remove(self, sid: int) -> None:
        with self._lock:
            self._timers.pop(sid, None)

    def run(self) -> None:
        self._running = True
        while self._running:
            now = time.monotonic()
            due: list[tuple[int, float, Callable[..., Any], tuple[Any, ...]]] = []
            with self._lock:
                for sid, (fire_at, interval_s, fn, args) in list(self._timers.items()):
                    if now >= fire_at:
                        due.append((sid, interval_s, fn, args))
            for sid, interval_s, fn, args in due:
                keep = fn(*args)
                with self._lock:
                    if sid in self._timers:
                        if keep:
                            self._timers[sid] = (
                                time.monotonic() + interval_s,
                                interval_s,
                                fn,
                                args,
                            )
                        else:
                            self._timers.pop(sid, None)
            try:
                fn, args = self._q.get(timeout=0.05)
                fn(*args)
            except queue.Empty:
                pass

    def quit(self) -> None:
        self._running = False


_glib_loop: Any = None
_fallback_loop: _FallbackLoop | None = None


def init() -> None:
    global _glib_loop, _fallback_loop
    if _GLib is not None:
        if _glib_loop is None:
            _glib_loop = _GLib.MainLoop()
    elif _fallback_loop is None:
        _fallback_loop = _FallbackLoop()


def run() -> None:
    init()
    if _glib_loop is not None:
        _glib_loop.run()
    elif _fallback_loop is not None:
        _fallback_loop.run()


def quit() -> None:
    if _glib_loop is not None:
        _glib_loop.quit()
    if _fallback_loop is not None:
        _fallback_loop.quit()


def idle_add(fn: Callable[..., Any], *args: Any) -> int:
    if _GLib is not None:
        res = _GLib.idle_add(fn, *args)
        return int(res) if res is not None else 0
    init()
    if _fallback_loop is None:
        raise RuntimeError("event loop not initialized")
    return _fallback_loop.idle_add(fn, *args)


def timeout_add(interval_ms: int, fn: Callable[..., Any], *args: Any) -> int:
    if _GLib is not None:
        res = _GLib.timeout_add(interval_ms, fn, *args)
        return int(res) if res is not None else 0
    init()
    if _fallback_loop is None:
        raise RuntimeError("event loop not initialized")
    return _fallback_loop.timeout_add(interval_ms, fn, *args)


def source_remove(source_id: int) -> None:
    if _GLib is not None:
        try:
            _GLib.source_remove(source_id)
        except Exception:
            pass
    elif _fallback_loop is not None:
        _fallback_loop.source_remove(source_id)


def install_signal_handlers(on_quit: Callable[[], None]) -> None:
    if _GLib is not None:

        def _handler(*_args: object) -> bool:
            on_quit()
            return True

        for sig in (signal.SIGINT, signal.SIGTERM, signal.SIGHUP):
            _GLib.unix_signal_add(_GLib.PRIORITY_DEFAULT, sig, _handler)
    else:

        def _py_handler(_sig: int, _frame: Any) -> None:
            on_quit()

        for sig in (signal.SIGINT, signal.SIGTERM, signal.SIGHUP):
            signal.signal(sig, _py_handler)
