"""Welcome dialog launcher bridged to `vinopop-gui onboarding` (VinoUI)."""

from __future__ import annotations

from collections.abc import Callable
from typing import Any

from ui.onboarding import show_onboarding


def show_welcome_dialog(
    settings: Any = None,
    *,
    on_open_plugins: Callable[[], None] | None = None,
) -> None:
    show_onboarding(settings, on_open_plugins=on_open_plugins)
