"""Custom button (recipe) wizard bridged to `vinopop-gui plugins --tab custom` (VinoUI)."""

from __future__ import annotations

from typing import Any

from ui.gui_bridge import spawn_window


class RecipeWizard:
    """Opens the VinoUI Plugin Manager on the Custom actions tab."""

    def __init__(self, initial: dict[str, Any] | None = None) -> None:
        self.initial = initial

    def show(self) -> None:
        spawn_window(["plugins", "--tab", "custom"])
