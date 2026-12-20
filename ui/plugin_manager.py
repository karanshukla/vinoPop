"""Plugin Manager window launcher bridged to `vinopop-gui plugins` (VinoUI)."""

from __future__ import annotations

from collections.abc import Callable
from pathlib import Path
from typing import Any

from ui.gui_bridge import spawn_window


def _recipe_row_text(
    path: Path,
    recipe: dict[str, Any] | None,
    bundled: dict[str, Any] | None = None,
    retired: dict[str, str] | None = None,
) -> tuple[str, str]:
    """Build safe (title, subtitle) strings for a custom recipe row."""
    del bundled
    data = recipe if isinstance(recipe, dict) else {}
    raw_name = data.get("name")
    title = raw_name.strip() if isinstance(raw_name, str) and raw_name.strip() else path.stem
    raw_action = data.get("action")
    if isinstance(raw_action, dict):
        raw_action = raw_action.get("type")
    action = raw_action.strip() if isinstance(raw_action, str) and raw_action.strip() else "custom"
    ret = retired or {}
    note = ret.get(path.name) or ret.get(path.stem)
    subtitle = f"{action} — No longer bundled. {note}" if note else action
    return title, subtitle


class PluginManagerDialog:
    """Launches the VinoUI Plugin Manager window (`vinopop-gui plugins`)."""

    def __init__(self, on_changed: Callable[[], None] | None = None) -> None:
        self._on_changed = on_changed

    def show(self, tab: str | None = None) -> None:
        args = ["plugins"]
        if tab:
            args.extend(["--tab", tab])
        spawn_window(args)
