"""Floating selection action bar bridged to `vinopop-gui popup --serve` (VinoUI).

Zero GTK4/Adwaita/GDK dependencies. Placement math stays in Python so the daemon
can compute monitor-clamped coordinates before sending `show` over JSON-lines IPC.
"""

from __future__ import annotations

import logging
import threading
import time
from collections.abc import Callable
from typing import Any

from core import actions
from core.classifier import ContentType
from core.settings import get_settings
from plugin_system import plugin_loader
from plugin_system.plugin_base import Plugin
from ui import icon_style, loop
from ui.gui_bridge import PersistentPopupClient

log = logging.getLogger("vinopop.popup")

_POINTER_GAP_Y = 44
_SELECTION_GAP_Y = 12
_EDGE_MARGIN = 8
_MAX_BAR_WIDTH = 1600

_last_activated_by_keyboard = False


def activated_by_keyboard() -> bool:
    """Whether the most recent popup action was triggered via keyboard navigation."""
    return _last_activated_by_keyboard


def reinstall_popup_css() -> None:
    """Compatibility no-op: VinoUI themes the popup bar directly."""


def _clamp_to_area(
    x: int,
    y: int,
    w: int,
    h: int,
    area_x: int,
    area_y: int,
    area_w: int,
    area_h: int,
) -> tuple[int, int]:
    cx = max(area_x + _EDGE_MARGIN, min(x, area_x + area_w - w - _EDGE_MARGIN))
    cy = max(area_y + _EDGE_MARGIN, min(y, area_y + area_h - h - _EDGE_MARGIN))
    return int(cx), int(cy)


def _spot_over_pointer(px: int, py: int, w: int, h: int) -> tuple[int, int]:
    x = px - w // 2
    y = py - h - _POINTER_GAP_Y
    if y < _EDGE_MARGIN:
        y = py + 24
    return int(max(_EDGE_MARGIN, x)), int(max(_EDGE_MARGIN, y))


def _spot_over_selection(rect: tuple[int, int, int, int], w: int, h: int) -> tuple[int, int]:
    rx, ry, rw, rh = rect
    x = rx + (rw - w) // 2
    y = ry - h - _SELECTION_GAP_Y
    if y < _EDGE_MARGIN:
        y = ry + rh + _SELECTION_GAP_Y
    return int(max(_EDGE_MARGIN, x)), int(max(_EDGE_MARGIN, y))


_FORCE_ALL_MODIFIERS = {"shift": 1 << 0, "ctrl": 1 << 2, "alt": 1 << 3, "super": 1 << 6}


def _force_all_held() -> bool:
    """Whether the popup_force_all_modifier key is held as the popup opens,
    read from X's live modifier mask (pinned by
    `tests/test_popup_plugins.py::test_holding_the_force_all_modifier_offers_every_match`)."""
    mod_name = str(get_settings().get("popup_force_all_modifier") or "").strip().lower()
    bit = _FORCE_ALL_MODIFIERS.get(mod_name)
    if bit is None:
        return False
    try:
        from Xlib import display as xdisplay

        dpy = xdisplay.Display()
    except Exception:
        return False
    try:
        return bool(dpy.screen().root.query_pointer().mask & bit)
    except Exception:
        return False
    finally:
        dpy.close()


def _plugins_for(text: str, ctype: ContentType, editable: bool) -> list[Plugin]:
    """The plugins to offer, in the user's order. Holding the force-all
    modifier skips the classifier for a selection it got wrong; a read-only
    field gets no plugin that edits it (pinned by
    `tests/test_popup_plugins.py::test_a_read_only_field_gets_no_editing_plugin`)."""
    if _force_all_held():
        plugins = [p for p in plugin_loader.all_plugins() if p.matches(text)]
        plugins = plugin_loader.in_user_order(plugins)
    else:
        plugins = plugin_loader.for_content_type(ctype, text)
    if not editable:
        plugins = [p for p in plugins if not p.requires_editable]
    return plugins


def _theme_pref(settings: Any) -> str:
    """The theme as vinopop-gui takes it (SettingsStore::theme_pref in gui/src/state.rs)."""
    theme = str(settings.get("theme") or "dark")
    if theme == "system" and settings.get("system_colors"):
        return "system-colors"
    return theme


class _PopupVisibilityProxy:
    """Minimal compatibility shim for `popup.win.get_visible()`."""

    def __init__(self, popup: PopupWindow) -> None:
        self._popup = popup

    def get_visible(self) -> bool:
        return self._popup.visible


class _XInputPoll:
    """Lightweight X11 Escape key poller (pure python-xlib, no GTK) used by speak.py."""

    def __init__(self, on_escape: Callable[[], None], interval_s: float = 0.08) -> None:
        self._on_escape = on_escape
        self._interval_s = interval_s
        self._stop = threading.Event()
        self._thread: threading.Thread | None = None

    def start(self) -> None:
        if self._thread is not None and self._thread.is_alive():
            return
        self._stop.clear()
        self._thread = threading.Thread(target=self._run, daemon=True, name="vinopop-esc-poll")
        self._thread.start()

    def stop(self) -> None:
        self._stop.set()

    def _run(self) -> None:
        try:
            from Xlib import XK
            from Xlib import display as xdisplay

            dpy = xdisplay.Display()
            esc_code = dpy.keysym_to_keycode(XK.XK_Escape)
        except Exception:
            return
        try:
            while not self._stop.wait(self._interval_s):
                try:
                    keymap = dpy.query_keymap()
                    if esc_code and (keymap[esc_code >> 3] & (1 << (esc_code & 7))):
                        self._on_escape()
                        return
                except Exception:
                    return
        finally:
            try:
                dpy.close()
            except Exception:
                pass


class PopupWindow:
    """Manages the floating selection action bar via `vinopop-gui popup --serve`."""

    def __init__(
        self,
        initial_grace_ms: int = 6500,
        leave_grace_ms: int = 4000,
        on_open_plugin_order: Callable[[], None] | None = None,
    ) -> None:
        self._initial_grace_ms = initial_grace_ms
        self._leave_grace_ms = leave_grace_ms
        self._on_open_plugin_order = on_open_plugin_order
        self._visible = False
        self._state_lock = threading.Lock()
        self.hotkey_shown_at: float = 0.0
        self.win = _PopupVisibilityProxy(self)
        self._current_text: str = ""
        self._handlers: dict[str, Callable[[bool], None]] = {}
        self._via_hotkey = False
        self._client = PersistentPopupClient(
            on_invoke=self._handle_invoke,
            on_open_plugin_order=self._handle_open_order,
            on_hidden=self._handle_hidden,
        )

    @property
    def visible(self) -> bool:
        with self._state_lock:
            return self._visible

    def _handle_hidden(self) -> None:
        with self._state_lock:
            self._visible = False

    def _handle_open_order(self) -> None:
        with self._state_lock:
            self._visible = False
        if self._on_open_plugin_order is not None:
            loop.idle_add(self._on_open_plugin_order)

    def _handle_invoke(self, action_id: str, force_copy: bool) -> None:
        global _last_activated_by_keyboard
        with self._state_lock:
            _last_activated_by_keyboard = self._via_hotkey
            self._visible = False
            handler = self._handlers.get(action_id)
        if handler is None:
            return
        threading.Thread(
            target=self._run_handler,
            args=(handler, force_copy),
            daemon=True,
            name="vinopop-action",
        ).start()

    @staticmethod
    def _run_handler(handler: Callable[[bool], None], force_copy: bool) -> None:
        try:
            handler(force_copy)
        except Exception:
            log.exception("popup action failed")

    def _estimate_size(self, count: int, settings: Any) -> tuple[int, int]:
        btn_size = max(16, min(32, settings.get_int("popup_button_size")))
        text_labels = bool(settings.get("popup_text_labels"))
        max_btns = max(4, min(40, settings.get_int("max_popup_buttons")))
        cols = min(max(count, 1), max_btns)
        item_w = btn_size + (78 if text_labels else 18)
        w = max(120, min(_MAX_BAR_WIDTH, cols * item_w + 18))
        h = btn_size + 30
        return w, h

    def show_for(
        self,
        text: str,
        x: int,
        y: int,
        ctype: ContentType,
        *,
        editable: bool = False,
        rect: tuple[int, int, int, int] | None = None,
        via_hotkey: bool = False,
    ) -> None:
        settings = get_settings()
        plugins = _plugins_for(text, ctype, editable)
        if not plugins:
            log.info("[popup] no plugins for %s (editable=%s)", ctype.value, editable)
            self.hide()
            return

        buttons: list[dict[str, str]] = []
        new_handlers: dict[str, Callable[[bool], None]] = {}

        for idx, plugin in enumerate(plugins):
            pid = f"plugin-{idx}"
            full_tip = (getattr(plugin, "tooltip", "") or "").strip() or plugin.name
            label = full_tip.split(" (", 1)[0].strip() or full_tip
            buttons.append(
                {
                    "id": pid,
                    "label": label,
                    "icon": icon_style.resolve(plugin.icon),
                    "tooltip": full_tip,
                }
            )
            new_handlers[pid] = self._make_plugin_runner(plugin, text)

        with self._state_lock:
            self._current_text = text
            self._via_hotkey = via_hotkey
            self._handlers = new_handlers

        w, h = self._estimate_size(len(buttons), settings)
        px, py = _spot_over_selection(rect, w, h) if rect else _spot_over_pointer(x, y, w, h)
        self._send_show(buttons, px, py, via_hotkey=via_hotkey, settings=settings)

    def _make_plugin_runner(self, plugin: Plugin, text: str) -> Callable[[bool], None]:
        def _run(force_copy: bool) -> None:
            if force_copy:
                with actions.force_copy_mode():
                    plugin.execute(text)
            else:
                plugin.execute(text)

        return _run

    def show_actions(
        self,
        items: list[tuple[str, str, Callable[[], None]]],
        x: int,
        y: int,
        *,
        via_hotkey: bool = False,
    ) -> None:
        if not items:
            self.hide()
            return
        settings = get_settings()
        buttons: list[dict[str, str]] = []
        new_handlers: dict[str, Callable[[bool], None]] = {}
        for idx, (icon_name, label, callback) in enumerate(items):
            aid = f"action-{idx}"
            buttons.append(
                {
                    "id": aid,
                    "label": label,
                    "icon": icon_style.resolve(icon_name),
                    "tooltip": label,
                }
            )

            def _runner(_force_copy: bool, cb: Callable[[], None] = callback) -> None:
                cb()

            new_handlers[aid] = _runner

        with self._state_lock:
            self._via_hotkey = via_hotkey
            self._handlers = new_handlers

        w, h = self._estimate_size(len(buttons), settings)
        px, py = _spot_over_pointer(x, y, w, h)
        self._send_show(buttons, px, py, via_hotkey=via_hotkey, settings=settings)

    def _send_show(
        self,
        buttons: list[dict[str, str]],
        x: int,
        y: int,
        *,
        via_hotkey: bool,
        settings: Any,
    ) -> None:
        if via_hotkey:
            self.hotkey_shown_at = time.monotonic()
        ok = self._client.send(
            {
                "cmd": "show",
                "buttons": buttons,
                "x": float(x),
                "y": float(y),
                "via_hotkey": via_hotkey,
                "button_size": float(settings.get_int("popup_button_size")),
                "text_labels": bool(settings.get("popup_text_labels")),
                "max_buttons": settings.get_int("max_popup_buttons"),
                "overflow_mode": str(settings.get("popup_overflow_mode") or "expand"),
                "icon_style": str(settings.get("icon_style") or "color"),
                "initial_grace_ms": self._initial_grace_ms,
                "leave_grace_ms": self._leave_grace_ms,
                "theme": _theme_pref(settings),
            }
        )
        with self._state_lock:
            self._visible = ok

    def hide(self) -> None:
        with self._state_lock:
            was_visible = self._visible
            self._visible = False
        if was_visible:
            self._client.send({"cmd": "hide"})

    def shutdown(self) -> None:
        with self._state_lock:
            self._visible = False
        self._client.close()
