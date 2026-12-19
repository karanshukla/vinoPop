"""First-run onboarding launcher bridged to `vinopop-gui onboarding` (VinoUI)."""

from __future__ import annotations

import threading
from collections.abc import Callable
from typing import Any

from ui import loop
from ui.gui_bridge import run_dialog


def show_onboarding(
    settings: Any = None,
    *,
    on_open_plugins: Callable[[], None] | None = None,
    on_download_model: Callable[[], None] | None = None,
) -> None:
    """Open the VinoUI first-run setup window in a background thread."""

    def _run() -> None:
        res = run_dialog(["onboarding"])
        if not res:
            return
        if res.get("download_model") and on_download_model is not None:

            def _start_download() -> bool:
                if settings is not None and hasattr(settings, "reload"):
                    settings.reload()
                on_download_model()
                return False

            loop.idle_add(_start_download)
        if res.get("open_plugins") and on_open_plugins is not None:

            def _open_plugins() -> bool:
                on_open_plugins()
                return False

            loop.idle_add(_open_plugins)

    threading.Thread(target=_run, daemon=True, name="vinopop-onboarding").start()
