# vinopop-plugin-version: 2
"""Display the selection in giant text on screen via VinoUI (`vinopop-gui large-type`)."""

from __future__ import annotations

from plugin_base import Plugin

from ui.gui_bridge import spawn_window


def _show_large(text: str) -> None:
    if text:
        spawn_window(["large-type"], stdin_text=text)


def register(register_plugin) -> None:
    register_plugin(
        Plugin(
            name="large-type",
            icon="zoom-in-symbolic",
            tooltip="Show as large text",
            handler=_show_large,
            content_types=(),
            priority=70,
        )
    )
