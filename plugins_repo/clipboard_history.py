# vinopop-plugin-version: 9
"""Clipboard history + snippets picker.

Two backing stores:
  - history.json   : rolling buffer of the last N clipboard entries
  - snippets.json  : pinned/named entries that never expire

The picker dialog has Recent + Snippets tabs, a search box, and pastes
the chosen entry at the cursor of whichever app had focus when the
picker was summoned (activates it over EWMH, then Ctrl+V over XTEST).

Activated either from the popup ("Clipboard…" plugin button) or from
the global clipboard_hotkey (default Super+Shift+V).

Settings (~/.config/vinopop/settings.json):
  "clipboard_history_size":   25
  "clipboard_history_images": true
  "clipboard_history_max_text_kb": 1024    (bigger copies aren't kept)
  "clipboard_history_max_image_mb": 20
  "clipboard_hotkey":         "super+shift+v"   (handled by main.py)
"""

from __future__ import annotations

import json
import logging
import os
import re
import select as _select
import shutil
import subprocess
import tempfile
import threading
import time
import uuid
from collections.abc import Callable
from dataclasses import asdict, dataclass, fields
from pathlib import Path

from plugin_base import Plugin

from ui import loop

_log = logging.getLogger("vinopop")

try:
    from settings import get_settings

    _settings = get_settings()
except Exception:
    _settings = None


def _cfg(key: str, default):
    if _settings is None:
        return default
    val = _settings.get(key, None)
    return val if val is not None else default


def _cfg_number(key: str, default, kind):
    """_cfg() for a number: a hand-edited non-number falls back to `default`
    (pinned by `tests/test_clipboard_store.py::test_non_numeric_history_size_falls_back_to_the_default`,
    `tests/test_clipboard_store.py::test_capture_still_works_with_a_bad_history_size`)."""
    from settings import as_number

    return as_number(key, _cfg(key, default), kind, default)


def _history_size() -> int:
    return max(1, _cfg_number("clipboard_history_size", 25, int))


def _capture_images() -> bool:
    return bool(_cfg("clipboard_history_images", True))


def _poll_interval() -> float:
    return max(0.1, _cfg_number("clipboard_poll_interval", 0.5, float))


def _max_text_bytes() -> int:
    return max(1, _cfg_number("clipboard_history_max_text_kb", 1024, int)) * 1024


def _max_image_bytes() -> int:
    return max(1, _cfg_number("clipboard_history_max_image_mb", 20, int)) * 1024 * 1024


# For the startup log line only; the getters above read the live setting.
HISTORY_SIZE = _history_size()
CAPTURE_IMAGES = _capture_images()
POLL_INTERVAL = _poll_interval()

from xdg_paths import CACHE_DIR as _LP_CACHE
from xdg_paths import CONFIG_DIR as _LP_CONFIG
from xdg_paths import DATA_DIR as _LP_DATA
from xdg_paths import make_private, open_private, private_dir

CACHE_DIR = _LP_CACHE / "clipboard"
HISTORY_FILE = CACHE_DIR / "history.json"
SNIPPETS_FILE = _LP_CONFIG / "snippets.json"
IMAGES_DIR = CACHE_DIR / "images"
# Outside the cache, so clearing it keeps pinned images (pinned by
# `tests/test_clipboard_store.py::test_a_pinned_image_survives_its_history_entry_ageing_out`)
SNIPPET_IMAGES_DIR = _LP_DATA / "snippet_images"


def _parse_triggers(text: str) -> list[str]:
    """The shortcodes in a comma-separated trigger field (";email, ;e")."""
    return [t.strip() for t in text.split(",") if t.strip()]


@dataclass
class Entry:
    """One row of history.json or snippets.json. Every field after `kind`
    has a default, so files saved before a field existed still load
    (pinned by `tests/test_clipboard_store.py::test_snippets_saved_before_the_flag_load_as_live`).

    `kind` is "text" or "image". `name`, `trigger` (comma-separated
    shortcodes), `usage_count` and `category` ("" is General) are for
    snippets. `image_hash` is the sha1 of an image's PNG, so a re-copy moves
    it up (pinned by `tests/test_clipboard_store.py::test_pasting_an_older_image_moves_it_up_without_a_second_file`).
    A `literal` entry pastes as written: text pinned from a selection is
    someone else's, so a {shell:...} in it must not run (pinned by
    `tests/test_clipboard_store.py::test_pin_as_snippet_saves_the_selection_as_literal`,
    `tests/test_snippet_shell.py::test_a_literal_snippet_never_reaches_the_shell`)."""

    id: str
    timestamp: float
    kind: str
    text: str = ""
    image_path: str = ""
    name: str = ""
    trigger: str = ""
    usage_count: int = 0
    category: str = ""
    image_hash: str = ""
    literal: bool = False

    def trigger_list(self) -> list[str]:
        return _parse_triggers(self.trigger)

    def preview(self, max_len: int = 80) -> str:
        """The row label. Sliced before the replaces, so a long copy isn't
        walked in full (pinned by
        `tests/test_clipboard_store.py::test_long_preview_matches_the_short_one`)."""
        if self.name:
            return "".join(c for c in self.name if ord(c) >= 0x20 and ord(c) != 0x7F)
        if self.kind == "image":
            return f"🖼  Image - {Path(self.image_path).name}"
        shown = self.text[: max_len + 1].replace("\n", "↵").replace("\t", "  ")
        shown = "".join(c for c in shown if ord(c) >= 0x20 and ord(c) != 0x7F)
        return shown[:max_len] + "…" if len(shown) > max_len else shown

    def search_haystack(self) -> str:
        """What the picker's search matches, lower-cased, cached per row
        because the filter asks on every keystroke. Not the image path
        (pinned by `tests/test_clipboard_store.py::test_image_path_is_not_searchable`,
        `tests/test_clipboard_store.py::test_search_haystack_follows_edits`)."""
        body = "image" if self.kind == "image" else self.text
        searched_fields = (self.name, self.trigger, body)
        cached = self.__dict__.get("_haystack")
        if cached is not None and cached[0] == searched_fields:
            return cached[1]
        haystack = "\n".join(searched_fields).lower()
        self.__dict__["_haystack"] = (searched_fields, haystack)
        return haystack


_history: list[Entry] = []
_snippets: list[Entry] = []
_history_lock = threading.Lock()
_snippets_lock = threading.Lock()
_watcher_thread: threading.Thread | None = None
_watcher_stop = threading.Event()


def _atomic_write_json(path: Path, data) -> None:
    """Write through a private temp file of its own, so concurrent saves
    don't share one (pinned by `tests/test_clipboard_store.py::test_concurrent_saves_are_not_lost`,
    `tests/test_clipboard_store.py::test_snippets_file_is_private`)."""
    private_dir(path.parent)
    fd, tmp = tempfile.mkstemp(dir=path.parent, prefix=path.name + ".", suffix=".tmp")
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as f:
            json.dump(data, f, ensure_ascii=False)
            f.flush()
            try:
                os.fsync(f.fileno())
            except OSError:
                pass
        os.replace(tmp, path)
    except BaseException:
        try:
            os.unlink(tmp)
        except OSError:
            pass
        raise


def _load_list(path: Path, target: list[Entry]) -> bool:
    """Append the entries in `path` to `target`. False if the file exists
    but can't be parsed; it is then copied to `.unreadable` before the next
    save replaces it (pinned by
    `tests/test_clipboard_store.py::test_unreadable_snippets_are_backed_up_not_overwritten`,
    `tests/test_clipboard_store.py::test_wrong_shape_counts_as_unreadable`). An
    unknown field is dropped, not its entry (pinned by
    `tests/test_clipboard_store.py::test_entries_with_unknown_fields_survive_a_load`)."""
    if not path.is_file():
        return True
    try:
        with path.open("r", encoding="utf-8") as f:
            data = json.load(f)
        if not isinstance(data, list):
            raise ValueError("expected a JSON list of entries")
        known = {f.name for f in fields(Entry)}
        for item in data:
            if not isinstance(item, dict):
                continue
            try:
                target.append(Entry(**{k: v for k, v in item.items() if k in known}))
            except TypeError:
                continue
        return True
    except (OSError, ValueError) as exc:  # JSONDecodeError is a ValueError
        print(f"[clipboard] could not load {path}: {exc}")
        try:
            backup = path.with_suffix(path.suffix + ".unreadable")
            if not backup.exists():
                shutil.copy2(path, backup)
                print(f"[clipboard] kept a copy at {backup}")
        except OSError:
            pass
        return False


def _save_history() -> None:
    with _history_lock:
        data = [asdict(e) for e in _history]
    try:
        _atomic_write_json(HISTORY_FILE, data)
    except OSError as exc:
        print(f"[clipboard] could not save history: {exc}")


def _save_snippets() -> None:
    with _snippets_lock:
        data = [asdict(e) for e in _snippets]
    try:
        _atomic_write_json(SNIPPETS_FILE, data)
    except OSError as exc:
        print(f"[clipboard] could not save snippets: {exc}")


def _same_content(a: Entry, b: Entry) -> bool:
    if a.kind != b.kind:
        return False
    if a.kind == "text":
        return a.text == b.text
    if a.image_hash and a.image_hash == b.image_hash:
        return True
    return bool(a.image_path) and a.image_path == b.image_path


def _promote_existing(entry: Entry) -> bool:
    """If history already holds this content, move that entry to the top
    and return True (pinned by
    `tests/test_clipboard_store.py::test_pasting_an_older_text_entry_moves_it_up`,
    `tests/test_clipboard_store.py::test_text_copied_again_after_an_image_comes_back_to_the_top`)."""
    with _history_lock:
        i = next((i for i, e in enumerate(_history) if _same_content(e, entry)), -1)
        if i < 0:
            return False
        if i > 0:
            found = _history.pop(i)
            found.timestamp = entry.timestamp
            _history.insert(0, found)
    if i > 0:
        _save_history()
    return True


def _add_entry(entry: Entry) -> None:
    if _promote_existing(entry):
        return
    evicted: list[Entry] = []
    with _history_lock:
        _history.insert(0, entry)
        while len(_history) > _history_size():
            evicted.append(_history.pop())
    _save_history()
    for old in evicted:
        _delete_history_image(old)


def _delete_history_image(entry: Entry) -> None:
    """Remove a dropped history entry's image file, unless a snippet uses it."""
    if entry.kind != "image" or not entry.image_path:
        return
    if _snippet_uses_image(entry.image_path):
        return
    try:
        Path(entry.image_path).unlink(missing_ok=True)
    except OSError:
        pass


def _snippet_uses_image(image_path: str) -> bool:
    """True if a snippet points at this image file: snippets pinned by
    older versions share the history copy (pinned by
    `tests/test_clipboard_store.py::test_eviction_keeps_an_image_an_older_pin_shares`,
    `tests/test_clipboard_store.py::test_delete_keeps_an_image_a_snippet_uses`)."""
    with _snippets_lock:
        return any(s.kind == "image" and s.image_path == image_path for s in _snippets)


def _remove_history_entry(entry_id: str) -> bool:
    """Delete one history entry and its image file unless a snippet still
    uses it, saving straight away. False if the entry was already gone
    (pinned by `tests/test_clipboard_store.py::test_delete_removes_the_entry_and_its_image`)."""
    with _history_lock:
        removed = [e for e in _history if e.id == entry_id]
        if not removed:
            return False
        _history[:] = [e for e in _history if e.id != entry_id]
    _save_history()
    for entry in removed:
        _delete_history_image(entry)
    return True


def _pin_entry(
    entry: Entry,
    name: str = "",
    trigger: str = "",
    category: str = "",
    text: str | None = None,
) -> str | None:
    """Copy a history entry into the persistent snippets store. `text`
    replaces the body of a text entry (the Pin dialog lets you edit it).
    Returns the new snippet's id, or None if an image couldn't be copied."""
    new_id = uuid.uuid4().hex[:12]
    image_path = ""
    if entry.kind == "image":
        dest = SNIPPET_IMAGES_DIR / f"{new_id}.png"
        try:
            private_dir(SNIPPET_IMAGES_DIR)
            with open(entry.image_path, "rb") as src, open_private(dest, "wb") as dst:
                shutil.copyfileobj(src, dst)
        except OSError as exc:
            print(f"[clipboard] could not copy the image to pin it: {exc}")
            return None
        image_path = str(dest)
    snippet = Entry(
        id=new_id,
        timestamp=time.time(),
        kind=entry.kind,
        text=entry.text if text is None or entry.kind != "text" else text,
        image_path=image_path,
        name=name,
        trigger=trigger.strip(),
        category=category.strip(),
        image_hash=entry.image_hash,
        literal=True,
    )
    with _snippets_lock:
        _snippets.insert(0, snippet)
    _save_snippets()
    _rebuild_trigger_index()
    return new_id


def _unpin_snippet(snippet_id: str) -> None:
    """Remove a snippet and its own image copy. An older pin's image lives
    in the history cache and is left for history to clean up."""
    with _snippets_lock:
        removed = [s for s in _snippets if s.id == snippet_id]
        _snippets[:] = [s for s in _snippets if s.id != snippet_id]
    _save_snippets()
    _rebuild_trigger_index()
    for s in removed:
        p = Path(s.image_path) if s.kind == "image" and s.image_path else None
        if p is not None and p.parent == SNIPPET_IMAGES_DIR and not _snippet_uses_image(str(p)):
            try:
                p.unlink(missing_ok=True)
            except OSError:
                pass


def _create_snippet(
    name: str, text: str, trigger: str = "", category: str = "", literal: bool = False
) -> None:
    """A new snippet not taken from history. `literal` pastes it as
    written, placeholders and all."""
    snippet = Entry(
        id=uuid.uuid4().hex[:12],
        timestamp=time.time(),
        kind="text",
        text=text,
        name=name,
        trigger=trigger.strip(),
        category=category.strip(),
        literal=literal,
    )
    with _snippets_lock:
        _snippets.insert(0, snippet)
    _save_snippets()
    _rebuild_trigger_index()


def _change_snippet(snippet_id: str, change: Callable[[Entry], None]) -> None:
    """Apply `change` to the snippet with this id, if it still exists."""
    with _snippets_lock:
        for snippet in _snippets:
            if snippet.id == snippet_id:
                change(snippet)
                break


def _set_snippet_category(snippet_id: str, category: str) -> None:
    _change_snippet(snippet_id, lambda s: setattr(s, "category", category.strip()))
    _save_snippets()


def _bump_usage(snippet_id: str) -> None:
    """Count one more paste of a snippet; a failed save doesn't block it."""
    _change_snippet(snippet_id, lambda s: setattr(s, "usage_count", int(s.usage_count or 0) + 1))
    try:
        _save_snippets()
    except Exception as exc:
        print(f"[clipboard] usage save failed (ignored): {exc}")


def _set_snippet_trigger(snippet_id: str, trigger: str) -> None:
    _change_snippet(snippet_id, lambda s: setattr(s, "trigger", trigger.strip()))
    _save_snippets()
    _rebuild_trigger_index()


# Rebuilt whenever snippets change; read by the trigger watcher's thread
_trigger_index: dict[str, Entry] = {}
_trigger_index_lock = threading.Lock()


def _find_trigger_conflicts(triggers: list[str], own_id: str = "") -> list[tuple]:
    """[(trigger, snippet label), ...] for each of `triggers` another
    snippet already claims; the snippet `own_id` doesn't clash with itself
    (pinned by `tests/test_plugins_clipboard_rules.py::test_a_trigger_another_snippet_has_is_a_conflict`,
    `tests/test_plugins_clipboard_rules.py::test_a_snippet_does_not_conflict_with_its_own_trigger`)."""
    if not triggers:
        return []
    conflicts: list[tuple] = []
    seen: set[str] = set()
    with _snippets_lock:
        for trig in triggers:
            for s in _snippets:
                if s.id == own_id:
                    continue
                if trig in s.trigger_list() and trig not in seen:
                    conflicts.append((trig, s.name or s.preview(40)))
                    seen.add(trig)
                    break
    return conflicts


def _rebuild_trigger_index() -> None:
    """Text snippets by trigger. On a shared trigger the newest snippet
    wins (pinned by `tests/test_plugins_clipboard_rules.py::test_the_newest_snippet_wins_a_shared_trigger`,
    `tests/test_plugins_clipboard_rules.py::test_an_image_snippet_has_no_trigger`)."""
    new_index: dict[str, Entry] = {}
    with _snippets_lock:
        for s in _snippets:
            if s.kind != "text":
                continue
            for trig in s.trigger_list():
                new_index.setdefault(trig, s)
    with _trigger_index_lock:
        _trigger_index.clear()
        _trigger_index.update(new_index)


def _rename_snippet(snippet_id: str, new_name: str) -> None:
    _change_snippet(snippet_id, lambda s: setattr(s, "name", new_name))
    _save_snippets()
    _rebuild_trigger_index()


def _set_snippet_text(snippet_id: str, new_text: str) -> None:
    _change_snippet(snippet_id, lambda s: setattr(s, "text", new_text))
    _save_snippets()


# Typing one of these checks the buffer for a trigger. Whitespace only, so a
# trigger can start with punctuation (pinned by
# `tests/test_plugins_clipboard_rules.py::test_whitespace_ends_a_trigger`,
# `tests/test_plugins_clipboard_rules.py::test_punctuation_does_not_end_a_trigger`)
_TRIGGER_CHARS = set(" \t\n")
_TRIGGER_BUFFER_MAX = 64

_trigger_watcher: _TriggerWatcher | None = None


class _TriggerWatcher:
    """Background XRecord listener. A snippet trigger followed by
    whitespace is expanded in place: the shortcode and the whitespace are
    backspaced, the rendered snippet pasted, the caret moved to {cursor}.

    It sees every keystroke, so it keeps only the last
    _TRIGGER_BUFFER_MAX characters, in memory only (pinned by
    `tests/test_trigger_expansion.py::test_the_watcher_keeps_only_the_newest_characters`).
    Off unless 'snippet_triggers_enabled' is set.
    """

    def __init__(self) -> None:
        self._stop = threading.Event()
        self._thread: threading.Thread | None = None
        self._buffer: list[str] = []
        self._lock = threading.Lock()
        # XRecord blocks the display it records on, so keycodes are looked
        # up on a second one
        self._record_display = None
        self._local_display = None
        self._ctx = None

    def start(self) -> None:
        if self._thread is not None and self._thread.is_alive():
            return
        self._stop.clear()
        self._thread = threading.Thread(
            target=self._run,
            daemon=True,
            name="vinopop-triggers",
        )
        self._thread.start()

    def stop(self) -> None:
        self._stop.set()
        # Unblocks record_enable_context() in _run()
        try:
            if self._local_display is not None and self._ctx is not None:
                self._local_display.record_disable_context(self._ctx)
                self._local_display.flush()
        except Exception:
            pass

    def _run(self) -> None:
        try:
            from Xlib import XK, X
            from Xlib import display as Xdisplay
            from Xlib.ext import record
            from Xlib.protocol import rq
        except ImportError:
            print("[triggers] python-xlib missing record extension - disabled")
            return
        try:
            self._record_display = Xdisplay.Display()
            self._local_display = Xdisplay.Display()
            v = self._local_display.record_get_version(0, 0)
            print(f"[triggers] XRecord {v.major_version}.{v.minor_version} ready")
        except Exception as exc:
            print(f"[triggers] could not open X displays: {exc}")
            return

        self._ctx = self._local_display.record_create_context(
            0,
            [record.AllClients],
            [
                {
                    "core_requests": (0, 0),
                    "core_replies": (0, 0),
                    "ext_requests": (0, 0, 0, 0),
                    "ext_replies": (0, 0, 0, 0),
                    "delivered_events": (0, 0),
                    "device_events": (X.KeyPress, X.KeyRelease),
                    "errors": (0, 0),
                    "client_started": False,
                    "client_died": False,
                }
            ],
        )

        def handler(reply):
            if reply.category != record.FromServer:
                return
            if reply.client_swapped:
                return
            data = reply.data
            while len(data):
                event, data = rq.EventField(None).parse_binary_value(
                    data,
                    self._record_display.display,
                    None,
                    None,
                )
                if event.type == X.KeyPress:
                    self._on_keypress(event, X, XK)

        try:
            self._local_display.record_enable_context(self._ctx, handler)
        except Exception as exc:
            print(f"[triggers] record_enable_context exited: {exc}")
        finally:
            try:
                self._local_display.record_free_context(self._ctx)
            except Exception:
                pass
            self._ctx = None

    def _forget_typed(self) -> None:
        with self._lock:
            self._buffer.clear()

    def _forget_last_char(self) -> None:
        with self._lock:
            if self._buffer:
                self._buffer.pop()

    def _on_keypress(self, event, X, XK) -> None:
        state = event.state
        chord = state & (X.ControlMask | X.Mod1Mask | X.Mod4Mask)
        if chord:
            self._forget_typed()
            return

        shift = bool(state & X.ShiftMask)
        caps = bool(state & X.LockMask)
        keysym = self._local_display.keycode_to_keysym(event.detail, 1 if shift else 0)
        if keysym == 0:
            return

        if keysym == XK.XK_BackSpace:
            self._forget_last_char()
            return
        if keysym in (XK.XK_Return, XK.XK_KP_Enter):
            self._handle_char("\n")
            return
        if keysym == XK.XK_Tab:
            self._handle_char("\t")
            return
        if keysym == XK.XK_Escape:
            self._forget_typed()
            return
        if keysym in _FUNCTION_KEYSYMS:
            return

        ch = self._keysym_to_char(keysym, caps, shift, XK)
        if not ch:
            return
        self._handle_char(ch)

    @staticmethod
    def _keysym_to_char(keysym, caps_lock: bool, shift: bool, XK) -> str | None:
        char = XK.keysym_to_string(keysym)
        if char is None or len(char) > 1:
            if keysym not in _LATIN1_KEYSYMS:
                return None
            char = chr(keysym)
        # Shift undoes Caps Lock. An approximation: non-Latin layouts vary
        if caps_lock and not shift and char.isalpha():
            return char.upper()
        if caps_lock and shift and char.isalpha():
            return char.lower()
        return char

    def _handle_char(self, ch: str) -> None:
        with self._lock:
            if ch not in _TRIGGER_CHARS:
                self._buffer.append(ch)
                del self._buffer[: max(0, len(self._buffer) - _TRIGGER_BUFFER_MAX)]
                return
            matched = _match_typed_trigger("".join(self._buffer))
            self._buffer.clear()
        if matched is not None:
            trigger, typed, snippet = matched
            loop.idle_add(_fire_trigger_expansion, trigger, typed, ch, snippet)


def _match_typed_trigger(typed_text: str) -> tuple[str, str, Entry] | None:
    """(trigger, as typed, snippet) for the trigger `typed_text` ends with,
    or None. The longest wins and case is ignored; the typed form is
    returned so its case can carry over to the expansion (pinned by
    `tests/test_trigger_expansion.py::test_the_longest_trigger_the_text_ends_with_wins`,
    `tests/test_trigger_expansion.py::test_a_trigger_inside_a_word_is_not_matched`)."""
    typed_lower = typed_text.lower()
    with _trigger_index_lock:
        for trigger in sorted(_trigger_index.keys(), key=len, reverse=True):
            trigger_lower = trigger.lower()
            if not typed_lower.endswith(trigger_lower):
                continue
            if not _trigger_word_boundary_ok(typed_text, trigger_lower):
                continue
            return trigger, typed_text[-len(trigger_lower) :], _trigger_index[trigger]
    return None


def _trigger_word_boundary_ok(buf: str, trig_lc: str) -> bool:
    """Whether `trig_lc`, already a suffix of `buf`, starts on a word
    boundary: at the start of `buf`, after a non-word character, or itself
    starting with one (";mvh") (pinned by
    `tests/test_trigger_expansion.py::test_word_boundary`)."""
    if len(buf) == len(trig_lc):
        return True
    before = buf[-(len(trig_lc) + 1)]
    return not _is_word_char(before) or not _is_word_char(trig_lc[0])


def _is_word_char(char: str) -> bool:
    return char.isalnum() or char == "_"


def _detect_case_style(typed: str) -> str:
    """'lower', 'title', 'upper' or 'mixed' for how a trigger was typed;
    no letters is 'lower', one capital alone 'title' (pinned by
    `tests/test_trigger_expansion.py::test_detect_case_style`)."""
    letters = [c for c in typed if c.isalpha()]
    if not letters:
        return "lower"
    if all(c.islower() for c in letters):
        return "lower"
    if all(c.isupper() for c in letters):
        return "upper" if len(letters) >= 2 else "title"
    if letters[0].isupper() and all(c.islower() for c in letters[1:]):
        return "title"
    return "mixed"


def _propagate_case(typed: str, output: str) -> str:
    """`output` in the case `typed` was typed in: title capitalises the
    first letter, upper all of it, lower and mixed leave it (pinned by
    `tests/test_trigger_expansion.py::test_propagate_case`)."""
    style = _detect_case_style(typed)
    if style in ("lower", "mixed"):
        return output
    if style == "upper":
        return output.upper()
    if style == "title":
        for i, c in enumerate(output):
            if c.isalpha():
                return output[:i] + c.upper() + output[i + 1 :]
    return output


def _active_window_haystacks() -> list[str]:
    """Lower-cased title and WM_CLASS of the focused window, from the
    platform backend (pinned by
    `tests/test_clipboard_store.py::test_trigger_blocklist_asks_the_backend_for_the_active_window`)."""
    try:
        from platform_backend import get_backend

        return [h.lower() for h in get_backend().active_window_haystacks()]
    except Exception as exc:  # noqa: BLE001
        print(f"[triggers] active-window check failed: {exc}")
        return []


# On Wayland, XRecord only sees XWayland clients and XTEST can't reach native
# windows, so the keyboards are read from /dev/input (needs the 'input'
# group), mapped with libxkbcommon, and expansions injected with ydotool.

# X keysyms for modifiers, arrows and F-keys, and the Latin-1 range
_FUNCTION_KEYSYMS = range(0xFF00, 0xFFFF + 1)
_LATIN1_KEYSYMS = range(0x20, 0xFF + 1)

# linux/input-event-codes.h
_EV_KEY = 0x01
_KEY_RELEASED, _KEY_PRESSED = 0, 1  # 2 is autorepeat
_KEY_BACKSPACE = 14
_KEY_LEFTCTRL = 29
_KEY_LEFTSHIFT = 42
_KEY_LEFTALT = 56
_KEY_RIGHTCTRL = 97
_KEY_LEFT = 105
_KEY_INSERT = 110
_KEY_LEFTMETA = 125
_KEY_RIGHTMETA = 126
# struct input_event: sec, usec, type, code, value
_INPUT_EVENT_FORMAT = "llHHi"
# A chord, not typing, drops a partial trigger. Not right Alt: as AltGr it
# types @ { } [ ] on many layouts.
_ABORT_MODS = {_KEY_LEFTCTRL, _KEY_RIGHTCTRL, _KEY_LEFTALT, _KEY_LEFTMETA, _KEY_RIGHTMETA}
# ydotool's keystrokes come back through /dev/input; until this monotonic
# time the watcher ignores them
_kbd_suppress_until = 0.0


def _is_wayland() -> bool:
    """Picks the trigger watcher's input path (evdev + ydotool), not the
    clipboard tool: see _wl_clipboard."""
    return bool(os.environ.get("WAYLAND_DISPLAY"))


def _wl_clipboard() -> bool:
    """Use wl-clipboard rather than xclip: only on the KDE Wayland backend.
    mutter has no data-control protocol, so wl-copy there steals focus or
    fails silently and wl-paste --primary can hang; elsewhere xclip goes
    through the compositor's X selection bridge (pinned by
    `tests/test_clipboard_store.py::test_history_uses_the_backends_clipboard_tool`)."""
    try:
        from platform_backend import get_backend

        return get_backend().name == "wayland_kde"
    except Exception:  # noqa: BLE001
        return False


def _x11():
    """platform_backend.x11 (python-xlib over XTEST), or None without it."""
    try:
        from platform_backend import x11

        return x11
    except Exception:  # noqa: BLE001 - no python-xlib
        return None


def _x_key(combo: str, repeat: int = 1, delay_s: float = 0.0, clear: bool = True) -> None:
    """Press `combo` `repeat` times, `delay_s` apart, lifting the held
    modifiers first when `clear`."""
    x11 = _x11()
    if x11 is None or not x11.send_keys(combo, repeat, delay_s, clear):
        print(f"[clipboard] cannot send {combo!r}: no XTEST")


def _x_keyup(*names: str) -> None:
    x11 = _x11()
    if x11 is not None:
        x11.release_keys(list(names))


def _x_activate(wid: str) -> bool:
    """Make `wid` the active window; True once it is."""
    x11 = _x11()
    return x11 is not None and x11.activate_window(wid)


def _x_can_inject() -> bool:
    x11 = _x11()
    return x11 is not None and x11.xtest_available()


def _ydotool_env() -> dict:
    sock = os.environ.get("YDOTOOL_SOCKET") or f"/run/user/{os.getuid()}/.ydotool_socket"
    return {**os.environ, "YDOTOOL_SOCKET": sock}


def _detect_xkb_layout() -> tuple:
    """(layout, variant, model) for the active keyboard, best-effort via
    localectl. Falls back to us/pc105. Multi-layout configs use the first."""
    layout, variant, model = "us", "", "pc105"
    try:
        out = subprocess.run(
            ["localectl", "status"], capture_output=True, text=True, timeout=2.0
        ).stdout
        for line in out.splitlines():
            s = line.strip()
            if s.startswith("X11 Layout:"):
                layout = s.split(":", 1)[1].strip() or layout
            elif s.startswith("X11 Variant:"):
                variant = s.split(":", 1)[1].strip()
            elif s.startswith("X11 Model:"):
                model = s.split(":", 1)[1].strip() or model
    except Exception:
        pass
    return layout.split(",")[0], variant.split(",")[0], model


class _XkbMapper:
    """libxkbcommon ctypes wrapper: evdev key code -> UTF-8 char under the
    live modifier state."""

    def __init__(self, layout: str, variant: str, model: str) -> None:
        import ctypes as C

        self._ok = False
        try:
            xkb = C.CDLL("libxkbcommon.so.0")
        except OSError:
            return
        self._xkb = xkb

        class _RN(C.Structure):
            _fields_ = [
                ("rules", C.c_char_p),
                ("model", C.c_char_p),
                ("layout", C.c_char_p),
                ("variant", C.c_char_p),
                ("options", C.c_char_p),
            ]

        xkb.xkb_context_new.restype = C.c_void_p
        xkb.xkb_context_new.argtypes = [C.c_int]
        xkb.xkb_keymap_new_from_names.restype = C.c_void_p
        xkb.xkb_keymap_new_from_names.argtypes = [C.c_void_p, C.POINTER(_RN), C.c_int]
        xkb.xkb_state_new.restype = C.c_void_p
        xkb.xkb_state_new.argtypes = [C.c_void_p]
        xkb.xkb_state_key_get_utf8.restype = C.c_int
        xkb.xkb_state_key_get_utf8.argtypes = [C.c_void_p, C.c_uint32, C.c_char_p, C.c_size_t]
        xkb.xkb_state_update_key.restype = C.c_int
        xkb.xkb_state_update_key.argtypes = [C.c_void_p, C.c_uint32, C.c_int]
        ctx = xkb.xkb_context_new(0)

        def _mk(lay, var, mod):
            rn = _RN(
                b"evdev",
                (mod or "pc105").encode(),
                (lay or "us").encode(),
                var.encode() if var else None,
                None,
            )
            return xkb.xkb_keymap_new_from_names(ctx, C.byref(rn), 0)

        km = _mk(layout, variant, model) or _mk("us", "", "pc105")
        if not km:
            return
        self._state = xkb.xkb_state_new(km)
        self._buf = C.create_string_buffer(16)
        self._ok = bool(self._state)

    def char_for_press(self, code: int) -> str:
        if not self._ok:
            return ""
        self._xkb.xkb_state_key_get_utf8(self._state, code + 8, self._buf, 16)
        return self._buf.raw.split(b"\x00", 1)[0].decode("utf-8", "replace")

    def update(self, code: int, down: bool) -> None:
        if self._ok:
            self._xkb.xkb_state_update_key(self._state, code + 8, 1 if down else 0)


class _WaylandTriggerWatcher(_TriggerWatcher):
    """evdev + xkb + ydotool variant of the trigger watcher for Wayland."""

    def __init__(self) -> None:
        super().__init__()
        layout, variant, model = _detect_xkb_layout()
        self._mapper = _XkbMapper(layout, variant, model)
        self._fds: list = []
        print(f"[triggers] Wayland watcher (layout={layout} variant={variant or '-'})")

    def _open_keyboards(self) -> list:
        import glob

        # by-path lists only physical keyboards, not ydotool's virtual one
        paths = set()
        for p in glob.glob("/dev/input/by-path/*-event-kbd"):
            try:
                paths.add(os.path.realpath(p))
            except OSError:
                pass
        if not paths:
            paths = set(glob.glob("/dev/input/event*"))
        fds = []
        for path in sorted(paths):
            try:
                fds.append(os.open(path, os.O_RDONLY | os.O_NONBLOCK))
            except OSError as exc:
                print(f"[triggers] cannot open {path}: {exc}")
        return fds

    def _run(self) -> None:
        if not getattr(self._mapper, "_ok", False):
            print("[triggers] libxkbcommon unavailable - Wayland triggers off")
            return
        self._fds = self._open_keyboards()
        if not self._fds:
            print(
                "[triggers] no readable keyboards - add yourself to the "
                "'input' group? Wayland triggers off"
            )
            return
        print(f"[triggers] watching {len(self._fds)} keyboard device(s)")
        import struct

        event_size = struct.calcsize(_INPUT_EVENT_FORMAT)
        try:
            while not self._stop.is_set():
                readable, _, _ = _select.select(self._fds, [], [], 0.5)
                for fd in readable:
                    try:
                        data = os.read(fd, event_size * 64)
                    except (BlockingIOError, OSError):
                        continue
                    for offset in range(0, len(data) - event_size + 1, event_size):
                        _sec, _usec, event_type, code, value = struct.unpack_from(
                            _INPUT_EVENT_FORMAT, data, offset
                        )
                        if event_type == _EV_KEY:
                            self._on_key(code, value)
        finally:
            for fd in self._fds:
                try:
                    os.close(fd)
                except OSError:
                    pass
            self._fds = []

    def _on_key(self, code: int, value: int) -> None:
        released, pressed = value == _KEY_RELEASED, value == _KEY_PRESSED
        if released:
            self._mapper.update(code, False)
            return
        is_chord = code in _ABORT_MODS
        is_backspace = code == _KEY_BACKSPACE
        ch = "" if (is_chord or is_backspace) else self._mapper.char_for_press(code)
        if pressed:
            self._mapper.update(code, True)
        injecting_our_own_keys = time.monotonic() < _kbd_suppress_until
        if injecting_our_own_keys:
            return
        if is_chord:
            self._forget_typed()
            return
        if is_backspace:
            self._forget_last_char()
            return
        if not ch:
            return
        if ch == "\r":
            ch = "\n"
        if ch.isprintable() or ch in _TRIGGER_CHARS:
            self._handle_char(ch)


def _trigger_blocked() -> bool:
    """Whether the active window matches trigger_blocklist_patterns (pinned
    by `tests/test_trigger_expansion.py::test_a_blocklisted_window_gets_nothing`)."""
    patterns = list(_cfg("trigger_blocklist_patterns", []) or [])
    if not patterns:
        return False
    return _matches_blocklist(patterns, _active_window_haystacks())


def _snapshot_clipboard() -> tuple[str, bytes] | None:
    """The clipboard as (type, data), for a trigger expansion to put back:
    the text, else the PNG. None when empty or unreadable, or a password
    manager's copy, whose restore would undo its auto-clear (pinned by
    `tests/test_clipboard_store.py::test_a_password_copy_is_not_snapshotted`)."""
    targets = _read_clipboard_targets()
    if not targets or _is_password_copy(targets):
        return None
    if any(t in _TEXT_TARGETS for t in targets):
        text = _read_clipboard_text()
        return ("text", text.encode("utf-8")) if text else None
    if "image/png" in targets:
        data = _read_clipboard_image()
        return ("image/png", data) if data else None
    return None


def _write_clipboard(kind: str, data: bytes, primary: bool = False) -> None:
    """Put `data` on CLIPBOARD (or PRIMARY). `kind` is "text" or a MIME type."""
    if _wl_clipboard():
        args = ["wl-copy", "--primary"] if primary else ["wl-copy"]
    else:
        args = ["xclip", "-selection", "primary" if primary else "clipboard"]
    if kind != "text":
        args += ["-t", kind]
    subprocess.run(args, input=data, check=False, timeout=2.0)


def _restore_clipboard(saved: tuple[str, bytes] | None, staged: str) -> None:
    """Put back what was on the clipboard before an expansion staged
    `staged` there, unless something else was copied since, marked as our
    own copy so history doesn't record it (pinned by
    `tests/test_clipboard_store.py::test_expansion_restores_the_clipboard`,
    `tests/test_trigger_expansion.py::test_a_newer_copy_is_not_overwritten_by_the_restore`,
    `tests/test_clipboard_store.py::test_expansion_text_and_the_restored_copy_are_not_recorded`)."""
    if saved is None or _read_clipboard_text() != staged:
        return
    kind, data = saved
    if kind == "text":
        _mark_own_copy(data.decode("utf-8"))
    else:
        import hashlib

        _mark_own_copy(hashlib.sha1(data, usedforsecurity=False).digest())
    try:
        _write_clipboard(kind, data)
    except (OSError, subprocess.SubprocessError) as exc:
        print(f"[triggers] could not restore the clipboard: {exc}")


# The waits between an expansion's steps, in seconds. Each one covers a race
# seen on a real desktop: docs/how-it-works.md, "Snippet trigger timing".
_BOUNDARY_KEY_RELEASE_WAIT = 0.06
_BACKSPACE_INTERVAL = 0.016
_AFTER_DELETE_WAIT = 0.08
_AFTER_PASTE_WAIT = 0.05
_BEFORE_MODIFIER_RELEASE_WAIT = 0.02
# The target app reads the clipboard after the paste key arrives: too short
# and it pastes what the user had there instead
_RESTORE_DELAY = 0.3
_YDOTOOL_AFTER_DELETE_WAIT = 0.03
_YDOTOOL_AFTER_STAGE_WAIT = 0.05
# How long the Wayland watcher ignores keys while ydotool injects: a base,
# plus a margin per injected key, then a tail after the last key
_YDOTOOL_SUPPRESS_BASE = 1.2
_YDOTOOL_SUPPRESS_PER_KEY = 0.02
_YDOTOOL_SUPPRESS_TAIL = 0.25


def _fire_trigger_expansion(
    trigger: str,
    typed: str,
    boundary_char: str,
    snippet: Entry,
) -> bool:
    """GLib idle callback: delete the typed trigger and boundary, then
    paste the rendered snippet in the case `typed` was typed in. An image
    or an {ask:} snippet is left to the picker (pinned by
    `tests/test_trigger_expansion.py::test_an_image_entry_is_never_typed`,
    `tests/test_trigger_expansion.py::test_an_ask_snippet_is_left_to_the_picker`)."""
    if snippet.kind != "text":
        return False
    if not snippet.literal and "{ask:" in snippet.text:
        print(f"[triggers] '{trigger}' has {{ask:}} - skipping (use picker)")
        return False
    if _trigger_blocked():
        print(f"[triggers] '{trigger}' skipped - active window is in blocklist")
        return False
    if snippet.literal:
        rendered, cursor_left = snippet.text, 0
    else:
        rendered, cursor_left, _ = render_placeholders(
            snippet.text,
            lambda _label: None,
        )
    rendered = _propagate_case(typed, rendered)
    _bump_usage(snippet.id)

    expand = _expand_with_ydotool if _is_wayland() else _expand_over_xtest
    typed_length = len(trigger) + len(boundary_char)
    threading.Thread(
        target=lambda: expand(typed_length, rendered, cursor_left),
        daemon=True,
        name="trigger-expansion",
    ).start()
    return False


def _expand_over_xtest(typed_length: int, rendered: str, cursor_left: int) -> None:
    """Checks its tools before deleting anything, so a failure leaves the
    trigger typed (pinned by `tests/test_trigger_expansion.py::test_without_xtest_nothing_is_deleted`,
    `tests/test_trigger_expansion.py::test_without_xclip_nothing_is_deleted`)."""
    if not _x_can_inject() or not shutil.which("xclip"):
        print("[triggers] no XTEST or no xclip - cannot expand")
        return
    time.sleep(_BOUNDARY_KEY_RELEASE_WAIT)
    # clear=False: lifting modifiers for a BackSpace sometimes left Ctrl stuck
    _x_key("BackSpace", repeat=typed_length, delay_s=_BACKSPACE_INTERVAL, clear=False)
    time.sleep(_AFTER_DELETE_WAIT)
    saved = _snapshot_clipboard()
    _mark_own_copy(rendered)
    try:
        _write_clipboard("text", rendered.encode("utf-8"))
    except (OSError, subprocess.SubprocessError):
        return
    _x_key("ctrl+v")
    if cursor_left > 0:
        time.sleep(_AFTER_PASTE_WAIT)
        _x_key("Left", repeat=cursor_left)
    # Restoring held modifiers races the user's key-up and can leave Ctrl
    # down, so they are released outright
    time.sleep(_BEFORE_MODIFIER_RELEASE_WAIT)
    _x_keyup("ctrl", "shift", "alt", "super", "Control_L", "Control_R")
    time.sleep(_RESTORE_DELAY)
    _restore_clipboard(saved, rendered)


def _ydotool_taps(key_code: int, count: int) -> list[str]:
    """`ydotool key` arguments for `count` presses and releases of one key."""
    return [f"{key_code}:1", f"{key_code}:0"] * count


def _expand_with_ydotool(typed_length: int, rendered: str, cursor_left: int) -> None:
    """The Wayland expansion (pinned by
    `tests/test_trigger_expansion.py::test_wayland_deletes_with_ydotool_and_pastes_with_shift_insert`,
    `tests/test_trigger_expansion.py::test_wayland_stages_clipboard_and_primary_and_puts_both_back`,
    `tests/test_trigger_expansion.py::test_wayland_without_ydotool_deletes_nothing`)."""
    clip_tool = "wl-copy" if _wl_clipboard() else "xclip"
    if not shutil.which("ydotool") or not shutil.which(clip_tool):
        print(f"[triggers] ydotool/{clip_tool} not found - cannot expand on Wayland")
        return
    global _kbd_suppress_until
    env = _ydotool_env()
    _kbd_suppress_until = (
        time.monotonic()
        + _YDOTOOL_SUPPRESS_BASE
        + _YDOTOOL_SUPPRESS_PER_KEY * (typed_length + cursor_left)
    )
    time.sleep(_BOUNDARY_KEY_RELEASE_WAIT)
    subprocess.run(
        ["ydotool", "key", *_ydotool_taps(_KEY_BACKSPACE, typed_length)], env=env, check=False
    )
    time.sleep(_YDOTOOL_AFTER_DELETE_WAIT)
    # Staged on the clipboard and on PRIMARY rather than typed: `ydotool
    # type` maps through a US keycode table and drops æ, ø, å
    saved = _snapshot_clipboard()
    saved_primary = _read_primary_selection()
    _mark_own_copy(rendered)
    try:
        _write_clipboard("text", rendered.encode("utf-8"))
        _write_clipboard("text", rendered.encode("utf-8"), primary=True)
    except (OSError, subprocess.SubprocessError):
        return
    time.sleep(_YDOTOOL_AFTER_STAGE_WAIT)
    # Shift+Insert: ydotool's Ctrl chords don't register on KWin
    shift_insert = [
        f"{_KEY_LEFTSHIFT}:1",
        f"{_KEY_INSERT}:1",
        f"{_KEY_INSERT}:0",
        f"{_KEY_LEFTSHIFT}:0",
    ]
    subprocess.run(["ydotool", "key", *shift_insert], env=env, check=False)
    if cursor_left > 0:
        time.sleep(_AFTER_PASTE_WAIT)
        subprocess.run(
            ["ydotool", "key", *_ydotool_taps(_KEY_LEFT, cursor_left)], env=env, check=False
        )
    _kbd_suppress_until = time.monotonic() + _YDOTOOL_SUPPRESS_TAIL
    time.sleep(_RESTORE_DELAY)
    _restore_clipboard(saved, rendered)
    if saved_primary and _read_primary_selection() == rendered:
        try:
            _write_clipboard("text", saved_primary.encode("utf-8"), primary=True)
        except (OSError, subprocess.SubprocessError):
            pass


def _maybe_start_trigger_watcher() -> None:
    """Honour the snippet_triggers_enabled setting. Idempotent."""
    global _trigger_watcher
    enabled = bool(_cfg("snippet_triggers_enabled", False))
    if enabled:
        if _trigger_watcher is None:
            _trigger_watcher = _WaylandTriggerWatcher() if _is_wayland() else _TriggerWatcher()
        _trigger_watcher.start()
    else:
        if _trigger_watcher is not None:
            _trigger_watcher.stop()


def _read_clipboard_targets() -> list[str]:
    if _wl_clipboard():
        try:
            out = subprocess.run(
                ["wl-paste", "--list-types"],
                capture_output=True,
                timeout=0.5,
            )
            return out.stdout.decode("utf-8", errors="replace").splitlines()
        except (OSError, subprocess.SubprocessError):
            return []
    try:
        out = subprocess.run(
            ["xclip", "-selection", "clipboard", "-t", "TARGETS", "-o"],
            capture_output=True,
            timeout=0.5,
        )
        return out.stdout.decode("utf-8", errors="replace").splitlines()
    except (OSError, subprocess.SubprocessError):
        return []


def _read_clipboard_target(target: str) -> bytes | None:
    """Raw bytes of one clipboard target, or None if it can't be read."""
    if _wl_clipboard():
        args = ["wl-paste", "-n", "-t", target]
    else:
        args = ["xclip", "-selection", "clipboard", "-t", target, "-o"]
    try:
        out = subprocess.run(args, capture_output=True, timeout=0.5)
    except (OSError, subprocess.SubprocessError):
        return None
    return out.stdout if out.returncode == 0 else None


# How password managers mark a copy for clipboard managers to leave alone.
# Lower-cased: X11 echoes an atom name in the case the app wrote it.
_PASSWORD_HINT_TARGET = "x-kde-passwordmanagerhint"  # nosec B105
_CONCEALED_TARGETS = ("application/x-nspasteboard-concealed-type",)


def _is_password_copy(targets: list[str]) -> bool:
    """A concealed copy, or a hint whose value is "secret" or can't be read:
    keeping a password by mistake is worse than missing one copy (pinned by
    `tests/test_clipboard_store.py::test_password_manager_copies_are_not_captured`,
    `tests/test_clipboard_store.py::test_a_non_secret_hint_value_is_captured`)."""
    lowered = {t.strip().lower(): t.strip() for t in targets}
    if any(t in lowered for t in _CONCEALED_TARGETS):
        return True
    if _PASSWORD_HINT_TARGET not in lowered:
        return False
    value = _read_clipboard_target(lowered[_PASSWORD_HINT_TARGET])
    if not value:
        return True
    return value.decode("utf-8", errors="replace").strip().lower() == "secret"


def _matches_blocklist(patterns: list[str], haystacks: list[str]) -> bool:
    for p in patterns:
        p_lc = (p or "").strip().lower()
        if p_lc and any(p_lc in h for h in haystacks):
            return True
    return False


def _capture_blocked() -> bool:
    """Whether the focused window, normally the app the copy came from,
    matches the popup's blocklist_patterns (pinned by
    `tests/test_clipboard_store.py::test_copies_from_a_blocklisted_window_are_not_captured`)."""
    patterns = list(_cfg("blocklist_patterns", []) or [])
    if not patterns:
        return False
    try:
        from platform_backend import get_backend

        haystacks = get_backend().active_window_haystacks()
    except Exception as exc:  # noqa: BLE001
        print(f"[clipboard] active-window check failed: {exc}")
        return False
    return _matches_blocklist(patterns, haystacks)


def _skip_capture(targets: list[str]) -> bool:
    """Call once per new copy, after the dedup check, so polling doesn't
    query the active window every interval. Logs nothing on purpose: not
    even the log should note that a password went by."""
    return _is_password_copy(targets) or _capture_blocked()


def _read_clipboard_text() -> str:
    if _wl_clipboard():
        # -n: wl-paste appends a newline that xclip doesn't
        for args in (["wl-paste", "-n", "-t", "text/plain"], ["wl-paste", "-n"]):
            try:
                out = subprocess.run(args, capture_output=True, timeout=0.5)
            except (OSError, subprocess.SubprocessError):
                continue
            if out.returncode == 0 and out.stdout:
                return out.stdout.decode("utf-8", errors="replace")
        return ""
    try:
        out = subprocess.run(
            ["xclip", "-selection", "clipboard", "-o"],
            capture_output=True,
            timeout=0.5,
        )
        return out.stdout.decode("utf-8", errors="replace")
    except (OSError, subprocess.SubprocessError):
        return ""


def _read_clipboard_image() -> bytes | None:
    if _wl_clipboard():
        try:
            out = subprocess.run(
                ["wl-paste", "-t", "image/png"],
                capture_output=True,
                timeout=1.0,
            )
            if out.returncode == 0 and out.stdout:
                return out.stdout
        except (OSError, subprocess.SubprocessError):
            pass
        return None
    try:
        out = subprocess.run(
            ["xclip", "-selection", "clipboard", "-t", "image/png", "-o"],
            capture_output=True,
            timeout=1.0,
        )
        if out.returncode == 0 and out.stdout:
            return out.stdout
    except (OSError, subprocess.SubprocessError):
        pass
    return None


_state = {"last_text": "", "last_image_hash": b""}

# What vinoPop itself just put on the clipboard (text or image sha1) -> the
# monotonic time until which the watcher doesn't record it
_OWN_COPY_TTL = 5.0
_own_copies: dict[str | bytes, float] = {}
_own_copies_lock = threading.Lock()


def _mark_own_copy(content: str | bytes) -> None:
    now = time.monotonic()
    with _own_copies_lock:
        for k in [k for k, t in _own_copies.items() if t < now]:
            del _own_copies[k]
        _own_copies[content] = now + _OWN_COPY_TTL


def _is_own_copy(content: str | bytes) -> bool:
    with _own_copies_lock:
        return _own_copies.get(content, 0.0) >= time.monotonic()


# Kept on disk so a restart with the same image on the clipboard doesn't
# save it again
_DEDUP_STATE_FILE = CACHE_DIR / "last_image.sha1"


def _load_dedup_state() -> None:
    try:
        _state["last_image_hash"] = _DEDUP_STATE_FILE.read_bytes()
    except OSError:
        pass


def _save_dedup_state(h: bytes) -> None:
    try:
        private_dir(CACHE_DIR)
        with open_private(_DEDUP_STATE_FILE, "wb") as f:
            f.write(h)
    except OSError:
        pass


def _sweep_orphan_images() -> None:
    """Delete cached image files that no history or snippet entry points
    at, left behind by entries that aged out during an earlier run."""
    if not IMAGES_DIR.is_dir():
        return
    with _history_lock:
        entries = list(_history)
    with _snippets_lock:
        entries += _snippets
    referenced = {
        Path(entry.image_path).name
        for entry in entries
        if entry.kind == "image" and entry.image_path
    }
    removed = 0
    for image in IMAGES_DIR.glob("*.png"):
        if image.name not in referenced:
            try:
                image.unlink()
                removed += 1
            except OSError:
                pass
    if removed:
        print(f"[clipboard] swept {removed} orphan image(s) from cache")


def _tighten_permissions() -> None:
    """Make files older versions wrote with the default umask private
    (pinned by `tests/test_clipboard_store.py::test_files_from_older_versions_are_made_private`)."""
    for d in (_LP_CACHE, CACHE_DIR, IMAGES_DIR, _LP_CONFIG, SNIPPET_IMAGES_DIR):
        make_private(d)
    for f in (HISTORY_FILE, SNIPPETS_FILE, _DEDUP_STATE_FILE):
        make_private(f)
        make_private(f.with_suffix(f.suffix + ".unreadable"))
    if IMAGES_DIR.is_dir():
        for p in IMAGES_DIR.glob("*.png"):
            make_private(p)


def _capture_current_clipboard() -> None:
    """Record what is on the clipboard now. Text wins over an image, since
    a LibreOffice cell comes with a bitmap of itself; an SVG-only copy is
    kept as text (pinned by `tests/test_clipboard_store.py::test_text_wins_when_an_image_is_offered_too`,
    `tests/test_clipboard_store.py::test_an_svg_only_copy_is_kept_as_text`,
    `tests/test_clipboard_store.py::test_a_stopped_watcher_captures_nothing`)."""
    if _watcher_stop.is_set():
        return
    try:
        targets = _read_clipboard_targets()
        if any(t in _TEXT_TARGETS for t in targets):
            _capture_text(_read_clipboard_text(), targets)
            return
        if not _capture_images() or not any(t.startswith("image/") for t in targets):
            return
        data = _read_clipboard_image()
        if data:
            _capture_image(data, targets)
        elif _SVG_TARGET in targets:
            svg = _read_clipboard_target(_SVG_TARGET)
            if svg:
                _capture_text(svg.decode("utf-8", errors="replace"), targets)
    except Exception as exc:  # noqa: BLE001
        print(f"[clipboard] capture error: {exc}")


_TEXT_TARGETS = ("UTF8_STRING", "TEXT", "STRING", "text/plain", "text/plain;charset=utf-8")
_SVG_TARGET = "image/svg+xml"


def _capture_image(data: bytes, targets: list[str]) -> None:
    import hashlib

    h = hashlib.sha1(data, usedforsecurity=False).digest()
    if h == _state["last_image_hash"]:
        return
    _state["last_image_hash"] = h
    _state["last_text"] = ""
    _save_dedup_state(h)
    if _is_own_copy(h) or _skip_capture(targets):
        return
    if len(data) > _max_image_bytes():
        print(f"[clipboard] not keeping a {len(data) // 1024} KB image (too big)")
        return
    eid = uuid.uuid4().hex[:12]
    path = IMAGES_DIR / f"{eid}.png"
    entry = Entry(
        id=eid, timestamp=time.time(), kind="image", image_path=str(path), image_hash=h.hex()
    )
    if _promote_existing(entry):
        return
    private_dir(CACHE_DIR)
    private_dir(IMAGES_DIR)
    try:
        with open_private(path, "wb") as f:
            f.write(data)
        _add_entry(entry)
    except OSError as exc:
        print(f"[clipboard] could not save image: {exc}")


def _capture_text(text: str, targets: list[str]) -> None:
    """Too big a copy is skipped, not cut: half a log pasted back is worse
    than none (pinned by `tests/test_clipboard_store.py::test_oversized_text_is_not_kept`)."""
    if not text or text == _state["last_text"] or not text.strip():
        return
    _state["last_text"] = text
    _state["last_image_hash"] = b""
    if _is_own_copy(text) or _skip_capture(targets):
        return
    size = len(text.encode("utf-8", errors="replace"))
    if size > _max_text_bytes():
        print(f"[clipboard] not keeping a {size // 1024} KB copy (too big)")
        return
    _add_entry(
        Entry(
            id=uuid.uuid4().hex[:12],
            timestamp=time.time(),
            kind="text",
            text=text,
        )
    )


def _watcher_loop() -> None:
    try:
        from Xlib import display
        from Xlib.ext import xfixes
    except ImportError:
        _poll_only_loop()
        return
    try:
        dpy = display.Display()
        dpy.xfixes_query_version()
        root = dpy.screen().root
        clipboard_atom = dpy.intern_atom("CLIPBOARD")
        dpy.xfixes_select_selection_input(
            root,
            clipboard_atom,
            xfixes.XFixesSetSelectionOwnerNotifyMask,
        )
        dpy.flush()
    except Exception as exc:  # noqa: BLE001
        print(f"[clipboard] XFixes unavailable ({exc}); polling")
        _poll_only_loop()
        return

    print("[clipboard] using XFixes selection events (CLIPBOARD)")
    fd = dpy.fileno()
    try:
        _capture_current_clipboard()
        while not _watcher_stop.is_set():
            try:
                readable, _, _ = _select.select([fd], [], [], _WATCHER_WAKE_S)
            except (OSError, ValueError):
                break
            if not readable:
                continue
            had_event = False
            while dpy.pending_events():
                _ = dpy.next_event()
                had_event = True
            if had_event and not _watcher_stop.is_set():
                time.sleep(0.05)
                _capture_current_clipboard()
    finally:
        try:
            dpy.close()
        except Exception:
            pass


# How often the XFixes loop checks for shutdown(), which joins it
_WATCHER_WAKE_S = 0.5


def _poll_only_loop() -> None:
    while not _watcher_stop.is_set():
        _capture_current_clipboard()
        _watcher_stop.wait(_poll_interval())


def shutdown() -> None:
    """Stop this copy's background threads, waiting for a capture in
    progress. plugin_loader calls it before it re-executes the file as a
    fresh module; otherwise the old watchers keep recording history and
    expanding snippets beside the new ones (pinned by
    `tests/test_clipboard_store.py::test_shutdown_stops_the_watchers`,
    `tests/test_clipboard_store.py::test_shutdown_waits_for_the_watcher`,
    `tests/test_clipboard_store.py::test_plugin_loader_shuts_down_the_previous_copy_before_reloading`)."""
    global _watcher_thread, _trigger_watcher
    _watcher_stop.set()
    if _watcher_thread is not None and _watcher_thread is not threading.current_thread():
        _watcher_thread.join(timeout=1.0)
    _watcher_thread = None
    if _trigger_watcher is not None:
        try:
            _trigger_watcher.stop()
        except Exception as exc:  # noqa: BLE001
            print(f"[clipboard] trigger watcher did not stop cleanly: {exc}")
        _trigger_watcher = None


def _start_watcher_once() -> None:
    global _watcher_thread
    if _watcher_thread is not None and _watcher_thread.is_alive():
        return
    _tighten_permissions()
    history_ok = _load_list(HISTORY_FILE, _history)
    snippets_ok = _load_list(SNIPPETS_FILE, _snippets)
    _load_dedup_state()
    every_reference_loaded = history_ok and snippets_ok
    if every_reference_loaded:
        _sweep_orphan_images()
    else:
        print("[clipboard] skipping orphan-image sweep - a reference file failed to load")
    _watcher_stop.clear()
    _watcher_thread = threading.Thread(
        target=_watcher_loop,
        daemon=True,
        name="vinopop-clipboard",
    )
    _watcher_thread.start()
    _rebuild_trigger_index()
    _maybe_start_trigger_watcher()
    print(
        f"[clipboard] watcher started (size={HISTORY_SIZE}, "
        f"images={CAPTURE_IMAGES}, snippets={len(_snippets)}, "
        f"triggers={len(_trigger_index)})"
    )


def _get_active_window() -> str | None:
    """The active X window's id as a decimal string, or None."""
    x11 = _x11()
    if x11 is None:
        return None
    wid = x11.active_window_id()
    return str(wid) if wid else None


# Substrings of WM_CLASS that paste with Ctrl+Shift+V (pinned by
# `tests/test_clipboard_store.py::test_picker_paste_key_follows_the_target_window_class`)
_TERMINAL_CLASSES = (
    "gnome-terminal",
    "konsole",
    "xfce4-terminal",
    "terminator",
    "tilix",
    "mate-terminal",
    "alacritty",
    "kitty",
    "xterm",
    "x-terminal-emulator",
)


def _paste_keystroke_for_window(wid: str | None) -> str:
    if not wid:
        return "ctrl+v"
    try:
        from platform_backend.x11 import window_wm_class

        wm_class = window_wm_class(wid)
    except Exception:  # noqa: BLE001 - no python-xlib
        return "ctrl+v"
    for term in _TERMINAL_CLASSES:
        if term in wm_class:
            return "ctrl+shift+v"
    return "ctrl+v"


def _paste_to_window(
    entry: Entry,
    target_window: str | None,
    cursor_left: int = 0,
) -> None:
    """Put the entry on the clipboard, focus the target window and type or
    paste it there, then send `cursor_left` Left arrows so the caret lands
    where a {cursor} placeholder was."""
    if not _copy_entry_to_clipboard(entry):
        return
    _log.info(
        "[clipboard.paste] target_window=%s kind=%s cursor_left=%d",
        target_window,
        entry.kind,
        cursor_left,
    )
    threading.Thread(
        target=lambda: _paste_into_window(entry, target_window, cursor_left),
        daemon=True,
        name="clipboard-paste",
    ).start()


def _copy_entry_to_clipboard(entry: Entry) -> bool:
    """False when an image entry's file can't be read, so there is nothing
    to paste."""
    if entry.kind == "text":
        _write_clipboard("text", entry.text.encode("utf-8"))
    elif entry.kind == "image":
        if not Path(entry.image_path).is_file():
            return False
        if _wl_clipboard():
            try:
                with open(entry.image_path, "rb") as image:
                    subprocess.run(
                        ["wl-copy", "-t", "image/png"],
                        stdin=image,
                        check=False,
                        timeout=2.0,
                    )
            except OSError:
                return False
        else:
            subprocess.run(
                ["xclip", "-selection", "clipboard", "-t", "image/png", "-i", entry.image_path],
                check=False,
            )
    return True


# In seconds; docs/how-it-works.md, "Pasting from the clipboard picker" has
# what each wait is for
_HOTKEY_RELEASE_WAIT = 0.06
_FOCUS_WAIT = 0.18
_TERMINAL_FOCUS_WAIT = 0.30
_REACTIVATE_WAIT = 0.12
_TYPING_INTERVAL = 0.001
_MAX_TYPED_CHARS = 2048
_CTRL_AND_SUPER_KEYS = (
    "ctrl",
    "shift",
    "alt",
    "super",
    "Control_L",
    "Control_R",
    "Super_L",
    "Super_R",
)
_EVERY_MODIFIER = (*_CTRL_AND_SUPER_KEYS, "Shift_L", "Shift_R", "Alt_L", "Alt_R")


def _activate_target_window(target_window: str) -> None:
    """Twice, by two routes: on muffin the first can return before focus
    has moved, and the picker (unlike the popup) took focus itself."""
    if not _x_activate(target_window):
        _log.warning("[clipboard.paste] activating %s timed out", target_window)
    if shutil.which("wmctrl"):
        try:
            hex_id = f"0x{int(target_window):08x}"
            subprocess.run(["wmctrl", "-ia", hex_id], check=False, capture_output=True, timeout=1.0)
        except (OSError, subprocess.SubprocessError, ValueError):
            pass


def _paste_into_window(entry: Entry, target_window: str | None, cursor_left: int) -> None:
    """Focus `target_window` and type or paste `entry` there.

    A short single line is typed, since Electron editors drop a synthetic
    Ctrl+V and a terminal's bracketed paste gets out of step; anything
    longer or with a newline or other control character is pasted, as typed
    lines would each run in a shell (pinned by `tests/test_clipboard_paste.py::test_a_short_line_is_typed_not_pasted`,
    `tests/test_clipboard_paste.py::test_text_at_the_typing_limit_is_typed_and_one_over_is_pasted`,
    `tests/test_clipboard_paste.py::test_several_lines_are_pasted_so_a_shell_does_not_run_each`,
    `tests/test_clipboard_paste.py::test_control_chars_fall_back_to_clipboard_paste`)."""
    if not (target_window and _x_can_inject()):
        if _is_wayland():
            try:
                from platform_backend import get_backend

                time.sleep(_FOCUS_WAIT)
                get_backend().paste()
                return
            except Exception as exc:  # noqa: BLE001
                _log.warning("[clipboard.paste] wayland fallback failed: %s", exc)
        _log.warning("[clipboard.paste] skipped - no target, or no XTEST")
        return
    paste_key = _paste_keystroke_for_window(target_window)
    is_terminal = paste_key == "ctrl+shift+v"
    # The hotkey's modifiers are still logically held until the user lets go
    time.sleep(_HOTKEY_RELEASE_WAIT)
    _x_keyup(*_EVERY_MODIFIER)
    _activate_target_window(target_window)
    time.sleep(_TERMINAL_FOCUS_WAIT if is_terminal else _FOCUS_WAIT)
    active = _get_active_window() or ""
    _log.info(
        "[clipboard.paste] active=%s target=%s sending=%s",
        active or "?",
        target_window,
        paste_key,
    )
    if active and active != target_window:
        _x_activate(target_window)
        time.sleep(_REACTIVATE_WAIT)
    x11 = _x11()
    types_it = (
        entry.kind == "text"
        and not any(ord(c) < 0x20 or ord(c) == 0x7F for c in entry.text)
        and len(entry.text) <= _MAX_TYPED_CHARS
        and x11 is not None
    )
    if types_it and x11 is not None:
        _log.info("[clipboard.paste] typing %d chars over XTEST", len(entry.text))
        if not x11.type_text(entry.text, delay_s=_TYPING_INTERVAL):
            _log.warning("[clipboard.paste] typing failed, pasting instead")
            _x_key(paste_key)
    else:
        _x_key(paste_key)
    if cursor_left > 0:
        time.sleep(_AFTER_PASTE_WAIT)
        _x_key("Left", repeat=cursor_left)
    # The window manager may have re-asserted one while activating (pinned by
    # `tests/test_clipboard_paste.py::test_held_modifiers_are_released_before_and_after`)
    _x_keyup(*_CTRL_AND_SUPER_KEYS)


_PLACEHOLDER_RE = re.compile(
    r"\{("
    r"date(?::[^}]+)?|time|datetime|weekday|clipboard|selection|cursor|name"
    r"|ask:[^}]+"
    r"|shell:[^}]+"
    r"|var:[A-Za-z0-9_-]+"
    r")\}"
)


def _resolve_var(name: str) -> str:
    """A variable from the snippet_variables setting, "" when undefined (pinned
    by `tests/test_snippet_placeholders.py::test_var_comes_from_the_snippet_variables_setting`)."""
    if _settings is None:
        return ""
    vars_dict = _settings.get("snippet_variables") or {}
    if not isinstance(vars_dict, dict):
        return ""
    return str(vars_dict.get(name, ""))


def _read_primary_selection() -> str:
    """The highlighted text (PRIMARY), "" when there is none. The backend
    reads it, since xclip can't see PRIMARY on Wayland."""
    try:
        from platform_backend import get_backend

        return get_backend().read_selection("primary") or ""
    except Exception:  # noqa: BLE001 - fall back to the X11 tool below
        pass
    try:
        out = subprocess.run(
            ["xclip", "-selection", "primary", "-o"],
            capture_output=True,
            timeout=0.5,
        )
        return out.stdout.decode("utf-8", errors="replace")
    except (OSError, subprocess.SubprocessError):
        return ""


def _render_shell_token(cmd: str) -> str:
    """`cmd`'s stdout through bash, without the trailing newline. With
    snippet_shell_enabled off, the token comes back as written so the user
    sees it didn't run (pinned by `tests/test_snippet_shell.py::test_off_returns_the_token_and_runs_nothing`,
    `tests/test_snippet_shell.py::test_on_runs_bash_with_a_timeout`,
    `tests/test_snippet_shell.py::test_a_timeout_is_reported_inline`)."""
    if not bool(_cfg("snippet_shell_enabled", False)):
        return f"{{shell:{cmd}}}"
    cmd = cmd.strip()
    if not cmd:
        return ""
    try:
        out = subprocess.run(
            ["bash", "-c", cmd],
            capture_output=True,
            text=True,
            timeout=_SHELL_TOKEN_TIMEOUT_S,
        )
        return out.stdout.rstrip("\n")
    except subprocess.TimeoutExpired:
        return f"[shell timeout: {cmd}]"
    except (OSError, subprocess.SubprocessError) as exc:
        return f"[shell error: {exc}]"


# So a runaway {shell:} snippet can't freeze the paste
_SHELL_TOKEN_TIMEOUT_S = 5.0

# Private-use characters never appear in real text, and unlike NUL nothing
# drops them
_CURSOR_SENTINEL = "\ue000CURSOR\ue000"


_DATE_MATH_RE = re.compile(r"^([+-]\d+)([dwmy])(?::(.+))?$")
# Months and years are not calendar-correct, on purpose
_DAYS_PER_UNIT = {"d": 1, "w": 7, "m": 30, "y": 365}


def _render_date_token(spec: str, now_struct) -> str:
    """What follows "date:" in a token, rendered against `now_struct`: a
    strftime format (`%A`), an offset (`+7d`, `-1w`, `+3m`, `-2y`) or both
    (`+7d:%A`)."""
    offset = _DATE_MATH_RE.match(spec)
    if offset is None:
        return time.strftime(spec, now_struct)
    count, unit, date_format = int(offset.group(1)), offset.group(2), offset.group(3)
    import datetime as _dt

    now = _dt.datetime.fromtimestamp(time.mktime(now_struct))
    shifted = now + _dt.timedelta(days=count * _DAYS_PER_UNIT[unit])
    return shifted.strftime(date_format or "%Y-%m-%d")


def _full_user_name() -> str:
    """The account's full name (the first GECOS field), else $USER, else
    "User"."""
    try:
        import pwd

        gecos = pwd.getpwuid(os.getuid()).pw_gecos or ""
        full_name = gecos.split(",", 1)[0].strip()
        if full_name:
            return full_name
    except (KeyError, OSError, ImportError):
        pass
    return os.environ.get("USER") or "User"


def render_placeholders(
    text: str,
    ask_callback: Callable[[list[tuple[str, list[str] | None]]], dict | None],
) -> tuple[str, int, bool]:
    """Expand the placeholder tokens in a snippet body. {clipboard} is read
    once, before the paste replaces it (pinned by
    `tests/test_snippet_placeholders.py::test_the_clipboard_is_read_once_however_often_it_is_used`).

    `ask_callback` is called once with every {ask:} field in the body and
    returns {label: answer}, or None when the user cancels.

    Returns (rendered text, Left arrows to send after the paste so the
    caret lands where {cursor} was, cancelled).
    """
    if "{" not in text:
        return text, 0, False

    ask_answers: dict | None = None
    ask_fields = _ask_fields(text)
    if ask_fields:
        ask_answers = ask_callback(ask_fields)
        if ask_answers is None:
            return text, 0, True

    clipboard_value: str | None = None

    def expand(match: re.Match[str]) -> str:
        nonlocal clipboard_value
        placeholder = match.group(1)
        now = time.localtime()
        if placeholder in _STRFTIME_TOKENS:
            return time.strftime(_STRFTIME_TOKENS[placeholder], now)
        kind, _, argument = placeholder.partition(":")
        if kind == "date":
            try:
                return _render_date_token(argument, now)
            except (ValueError, TypeError):
                return match.group(0)
        if placeholder == "name":
            return _full_user_name()
        if placeholder == "clipboard":
            if clipboard_value is None:
                clipboard_value = _read_clipboard_text() or ""
            return clipboard_value
        if placeholder == "selection":
            return _read_primary_selection()
        if placeholder == "cursor":
            return _CURSOR_SENTINEL
        if kind == "ask":
            label, _options = _parse_ask_field(argument)
            if ask_answers is not None and label in ask_answers:
                return ask_answers[label]
            return ""
        if kind == "shell":
            return _render_shell_token(argument)
        if kind == "var":
            return _resolve_var(argument)
        return match.group(0)

    rendered, cursor_left = _take_out_cursor(_PLACEHOLDER_RE.sub(expand, text))
    return rendered, cursor_left, False


_STRFTIME_TOKENS = {
    "date": "%Y-%m-%d",
    "time": "%H:%M",
    "datetime": "%Y-%m-%d %H:%M",
    "weekday": "%A",
}
_UNLABELLED_ASK = "Value"

AskField = tuple[str, list[str] | None]


def _parse_ask_field(spec: str) -> AskField:
    """(label, choices) of what follows "ask:". {ask:Status|Open|Closed}
    is a dropdown; without choices (None) it is free text."""
    label, *choices = spec.split("|")
    options = [choice.strip() for choice in choices if choice.strip()]
    return label.strip() or _UNLABELLED_ASK, options or None


def _ask_fields(text: str) -> list[AskField]:
    """Each {ask:} label once, in order of first appearance, so one dialog
    gathers every answer."""
    fields: dict[str, list[str] | None] = {}
    for match in _PLACEHOLDER_RE.finditer(text):
        kind, _, argument = match.group(1).partition(":")
        if kind == "ask":
            label, options = _parse_ask_field(argument)
            fields.setdefault(label, options)
    return list(fields.items())


def _take_out_cursor(rendered: str) -> tuple[str, int]:
    """(text without the cursor marks, characters after the first mark)."""
    before, mark, after = rendered.partition(_CURSOR_SENTINEL)
    if not mark:
        return rendered, 0
    after = after.replace(_CURSOR_SENTINEL, "")
    return before + after, len(after)


_PICKER_W = 580
_PICKER_H = 540
# Away from the pointer, so the next click doesn't land on a row
_PICKER_OFFSET_X = 12
_PICKER_OFFSET_Y = 12


def _is_wayland_kde() -> bool:
    try:
        from platform_backend import get_backend

        return get_backend().name == "wayland_kde"
    except Exception:
        return False


# ── VinoUI Clipboard & Snippets Picker Bridge ─────────────────────────────────


def _format_age(ts: float) -> str:
    delta = max(0, int(time.time() - ts))
    if delta < 60:
        return "just now"
    if delta < 3600:
        return f"{delta // 60}m ago"
    if delta < 86400:
        return f"{delta // 3600}h ago"
    return f"{delta // 86400}d ago"


def _picker_payload(initial_tab: str = "recent") -> dict:
    with _history_lock:
        hist = [
            {
                "id": e.id,
                "kind": e.kind,
                "text": e.text,
                "preview": e.preview() if e.kind == "text" else "[Image]",
                "timestamp": _format_age(e.timestamp),
            }
            for e in _history
        ]
    with _snippets_lock:
        snips = [
            {
                "id": s.id,
                "name": s.name or ("[Image]" if s.kind == "image" else s.text[:40]),
                "body": "[Image]" if s.kind == "image" else s.text,
                "trigger": s.trigger,
                "category": s.category,
            }
            for s in _snippets
        ]
    return {"history": hist, "snippets": snips, "initial_tab": initial_tab}


def _ask_placeholders_dialog(fields: list[AskField]) -> dict[str, str] | None:
    """Prompt the user for `{ask:...}` snippet fields via `vinopop-gui ask-placeholders`
    (pinned by `tests/test_snippet_placeholders.py::test_the_ask_dialog_gets_labels_and_choices`)."""
    if not fields:
        return {}
    from ui.gui_bridge import run_dialog

    payload = [{"label": label, "options": options or []} for label, options in fields]
    res = run_dialog(["ask-placeholders"], {"fields": payload})
    if not res or res.get("cancelled"):
        return None
    values = res.get("values")
    if not isinstance(values, dict):
        return None
    return {str(k): str(v) for k, v in values.items()}


def _unmark_literal_if_placeholder_added(snippet: Entry, new_body: str) -> None:
    """Make a pinned snippet live once the user types a placeholder into it.
    One already in the pinned text is someone else's and stays inert (pinned by
    `tests/test_clipboard_store.py::test_renaming_a_pinned_snippet_keeps_it_literal`,
    `tests/test_clipboard_store.py::test_adding_a_placeholder_makes_a_pinned_snippet_live`)."""
    added = set(_PLACEHOLDER_RE.findall(new_body)) - set(_PLACEHOLDER_RE.findall(snippet.text))
    if added:
        snippet.literal = False


def _handle_picker_action(res: dict, target_window: str | None) -> str | None:
    """Execute one picker action. Returns a tab name to reopen on, or None to stay closed."""
    action = res.get("action")
    if action == "paste_history":
        eid = str(res.get("id") or "")
        with _history_lock:
            entry = next((e for e in _history if e.id == eid), None)
        if entry is not None:
            _paste_to_window(entry, target_window)
        return None
    if action == "paste_snippet":
        sid = str(res.get("id") or "")
        with _snippets_lock:
            snip = next((s for s in _snippets if s.id == sid), None)
        if snip is not None:
            _bump_usage(snip.id)
            if snip.kind == "text" and not snip.literal:
                rendered, cursor_left, cancelled = render_placeholders(
                    snip.text, _ask_placeholders_dialog
                )
                if cancelled:
                    return None
                temp = Entry(
                    id=snip.id,
                    kind="text",
                    text=rendered,
                    timestamp=snip.timestamp,
                )
                _paste_to_window(temp, target_window, cursor_left=cursor_left)
            else:
                _paste_to_window(snip, target_window)
        return None
    if action == "pin_history":
        eid = str(res.get("id") or "")
        with _history_lock:
            entry = next((e for e in _history if e.id == eid), None)
        if entry is not None:
            _pin_entry(entry)
        return "recent"
    if action == "delete_history":
        _remove_history_entry(str(res.get("id") or ""))
        return "recent"
    if action == "save_snippet":
        sid = res.get("id")
        name = str(res.get("name") or "").strip()
        body = str(res.get("body") or "")
        trigger = str(res.get("trigger") or "").strip()
        category = str(res.get("category") or "").strip()
        if sid:
            _change_snippet(str(sid), lambda s: _unmark_literal_if_placeholder_added(s, body))
            _rename_snippet(str(sid), name)
            _set_snippet_text(str(sid), body)
            _set_snippet_trigger(str(sid), trigger)
            _set_snippet_category(str(sid), category)
        else:
            _create_snippet(name=name, text=body, trigger=trigger, category=category)
        return "snippets"
    if action == "delete_snippet":
        _unpin_snippet(str(res.get("id") or ""))
        return "snippets"
    return None


def open_picker(target_window: str | None = None) -> None:
    """Open the VinoUI clipboard & snippets picker on a background thread."""

    def _run() -> None:
        from ui.gui_bridge import run_dialog

        tab = "recent"
        while True:
            res = run_dialog(["clipboard"], _picker_payload(initial_tab=tab))
            if not res or res.get("action") == "cancel":
                break
            next_tab = _handle_picker_action(res, target_window)
            if next_tab is None:
                break
            tab = next_tab

    threading.Thread(target=_run, daemon=True, name="vinopop-clipboard-picker").start()


def _open_from_popup(_text: str) -> None:
    window_to_paste_into = _get_active_window()
    open_picker(window_to_paste_into)


def register(register_plugin) -> None:
    if not bool(_cfg("clipboard_history_enabled", True)):
        print("[clipboard] disabled in settings - not registering")
        return
    _start_watcher_once()
    register_plugin(
        Plugin(
            name="clipboard-history",
            icon="vinopop-clipboard-symbolic",
            tooltip="Clipboard & snippets",
            handler=_open_from_popup,
            content_types=(),
            priority=5,
        )
    )
