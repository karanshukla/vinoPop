"""The theme the popup is told to draw in."""

import pytest

from ui.popup import _theme_pref


@pytest.mark.parametrize(
    ("settings", "theme"),
    [
        ({}, "system"),
        ({"theme": "light"}, "light"),
        ({"theme": "dark"}, "dark"),
        ({"theme": "system"}, "system"),
        ({"theme": "system", "system_colors": True}, "system+colors"),
        ({"theme": "dark", "system_colors": True}, "dark+colors"),
        ({"theme": "light", "system_colors": True}, "light+colors"),
    ],
)
def test_theme_and_system_colors_are_independent(settings, theme):
    assert _theme_pref(settings) == theme
