"""Theme preference helpers (VinoUI applies themes natively in `vinopop-gui`)."""

from __future__ import annotations

VALID_THEMES = ("dark", "light", "system")

_current_theme = "dark"


def normalize_theme(mode: str | None) -> str:
    m = (mode or "dark").strip().lower()
    return m if m in VALID_THEMES else "dark"


def install_premium_theme(mode: str = "dark") -> str:
    """Record the active theme preference; VinoUI reads it from settings.json."""
    global _current_theme
    _current_theme = normalize_theme(mode)
    return _current_theme


def current_theme() -> str:
    return _current_theme
