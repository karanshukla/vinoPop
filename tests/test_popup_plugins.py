"""ui/popup.py's PopupWindow.show_for, up to the JSON it sends vinopop-gui."""

import types

import pytest

from core.classifier import ContentType
from core.settings import DEFAULTS
from plugin_system import plugin_loader
from plugin_system.plugin_base import Plugin
from ui import popup as popup_mod


class _Recorder:
    def __init__(self, *_args, **_kwargs) -> None:
        self.sent: list[dict] = []

    def send(self, command: dict) -> bool:
        self.sent.append(command)
        return True

    def close(self) -> None:
        pass


@pytest.fixture
def settings(monkeypatch):
    stored = dict(DEFAULTS)
    fake = types.SimpleNamespace(
        get=lambda key, default=None: stored.get(key, default),
        get_int=lambda key: int(stored.get(key) or 0),
    )
    monkeypatch.setattr(popup_mod, "get_settings", lambda: fake)
    monkeypatch.setattr(plugin_loader, "_PLUGINS", [])
    monkeypatch.setattr(popup_mod, "PersistentPopupClient", _Recorder)
    return stored


def _plugin(name: str, **kw) -> Plugin:
    return Plugin(name=name, icon="edit-copy-symbolic", tooltip=name, handler=print, **kw)


def _shown_labels(popup) -> list[str]:
    (show,) = [c for c in popup._client.sent if c["cmd"] == "show"]
    return [b["label"] for b in show["buttons"]]


def test_show_for_sends_the_matching_plugins_as_buttons(settings):
    plugin_loader._PLUGINS.extend([_plugin("Copy"), _plugin("Search")])
    popup = popup_mod.PopupWindow()
    popup.show_for("hello", 10, 10, ContentType.PLAIN_TEXT)
    assert _shown_labels(popup) == ["Copy", "Search"]
    assert popup.visible


def test_show_for_uses_short_human_readable_tooltip_as_label(settings):
    plugin_loader._PLUGINS.extend(
        [
            Plugin(
                name="paste-and-enter",
                icon="edit-paste-symbolic",
                tooltip="Paste & Enter (paste clipboard, then press Return)",
                handler=print,
            ),
            Plugin(
                name="ai-explain",
                icon="dialog-question-symbolic",
                tooltip="Explain",
                handler=print,
            ),
        ]
    )
    popup = popup_mod.PopupWindow()
    popup.show_for("hello", 10, 10, ContentType.PLAIN_TEXT)
    assert _shown_labels(popup) == ["Paste & Enter", "Explain"]


def test_two_plugins_with_one_name_get_their_own_buttons(settings):
    plugin_loader._PLUGINS.extend([_plugin("Copy"), _plugin("Copy")])
    popup = popup_mod.PopupWindow()
    popup.show_for("hello", 10, 10, ContentType.PLAIN_TEXT)
    (show,) = popup._client.sent
    ids = [b["id"] for b in show["buttons"]]
    assert len(set(ids)) == 2


def test_a_read_only_field_gets_no_editing_plugin(settings):
    plugin_loader._PLUGINS.extend([_plugin("Copy"), _plugin("Cut", requires_editable=True)])
    popup = popup_mod.PopupWindow()
    popup.show_for("hello", 10, 10, ContentType.PLAIN_TEXT, editable=False)
    assert _shown_labels(popup) == ["Copy"]


def test_holding_the_force_all_modifier_offers_every_match(settings, monkeypatch):
    plugin_loader._PLUGINS.extend(
        [_plugin("Copy"), _plugin("Open URL", content_types=(ContentType.URL,))]
    )
    monkeypatch.setattr(popup_mod, "_force_all_held", lambda: True)
    popup = popup_mod.PopupWindow()
    popup.show_for("hello", 10, 10, ContentType.PLAIN_TEXT)
    assert _shown_labels(popup) == ["Copy", "Open URL"]


def test_no_matching_plugin_sends_nothing(settings):
    popup = popup_mod.PopupWindow()
    popup.show_for("hello", 10, 10, ContentType.PLAIN_TEXT)
    assert popup._client.sent == []
    assert not popup.visible


def test_a_long_row_is_centred_by_its_full_width(settings):
    plugin_loader._PLUGINS.extend(_plugin(f"p{i}") for i in range(20))
    popup = popup_mod.PopupWindow()
    popup.show_for("hello", 1000, 500, ContentType.PLAIN_TEXT)
    (show,) = popup._client.sent
    row_width = 20 * (settings["popup_button_size"] + 18) + 18
    assert show["x"] == 1000 - row_width // 2
