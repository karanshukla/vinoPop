"""Settings window launcher bridged to `vinopop-gui settings` (VinoUI)."""

from __future__ import annotations

from collections.abc import Callable

from ui.gui_bridge import spawn_window


class SettingsDialog:
    """Launches the VinoUI Settings window (`vinopop-gui settings`)."""

    def __init__(
        self,
        on_changed: Callable[[], None] | None = None,
        on_restart: Callable[[], None] | None = None,
        on_open_plugins: Callable[..., None] | None = None,
    ) -> None:
        self._on_changed = on_changed
        self._on_restart = on_restart
        self._on_open_plugins = on_open_plugins

    def show(self, page: str | None = None) -> None:
        args = ["settings"]
        if page:
            args.extend(["--page", page])
        spawn_window(args)
