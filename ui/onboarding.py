"""First-run onboarding launcher bridged to `vinopop-gui onboarding` (VinoUI)."""

from __future__ import annotations

import threading
from collections.abc import Callable
from typing import Any

from ui.gui_bridge import run_dialog


def show_onboarding(
    settings: Any = None,
    *,
    on_open_plugins: Callable[[], None] | None = None,
    on_download_model: Callable[[], None] | None = None,
) -> None:
    """Open the VinoUI first-run setup window in a background thread."""
    del settings

    def _run() -> None:
        res = run_dialog(["onboarding"])
        if not res:
            return
        if res.get("download_model") and on_download_model is not None:
            on_download_model()
        if res.get("open_plugins") and on_open_plugins is not None:
            on_open_plugins()

    threading.Thread(target=_run, daemon=True, name="vinopop-onboarding").start()
