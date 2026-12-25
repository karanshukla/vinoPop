"""The theme the popup is told to draw in."""

import pytest

from ui.popup import _theme_pref


@pytest.mark.parametrize(
    ("settings", "theme"),
    [
        ({}, "dark"),
        ({"theme": "light"}, "light"),
        ({"theme": "system"}, "system"),
        ({"theme": "system", "system_colors": True}, "system-colors"),
        ({"theme": "dark", "system_colors": True}, "dark"),
    ],
)
def test_system_colors_go_with_the_system_theme(settings, theme):
    assert _theme_pref(settings) == theme
