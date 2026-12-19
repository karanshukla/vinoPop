"""Tests for the VinoUI settings/plugins launchers and zero-GTK4 invariant."""

from __future__ import annotations

from pathlib import Path
from unittest import mock

from ui import gui_bridge
from ui.plugin_manager import PluginManagerDialog
from ui.settings_gui import SettingsDialog

REPO = Path(__file__).resolve().parent.parent


def test_settings_dialog_spawns_vinopop_gui() -> None:
    with mock.patch("ui.settings_gui.spawn_window") as spawn:
        dlg = SettingsDialog()
        dlg.show()
        spawn.assert_called_once_with(["settings"])

    with mock.patch("ui.settings_gui.spawn_window") as spawn:
        dlg = SettingsDialog()
        dlg.show(page="about")
        spawn.assert_called_once_with(["settings", "--page", "about"])


def test_plugin_manager_dialog_spawns_vinopop_gui() -> None:
    with mock.patch("ui.plugin_manager.spawn_window") as spawn:
        dlg = PluginManagerDialog()
        dlg.show()
        spawn.assert_called_once_with(["plugins"])

    with mock.patch("ui.plugin_manager.spawn_window") as spawn:
        dlg = PluginManagerDialog()
        dlg.show(tab="order")
        spawn.assert_called_once_with(["plugins", "--tab", "order"])


def test_floating_windows_run_on_xwayland() -> None:
    """winit chooses Wayland whenever WAYLAND_DISPLAY is set, and a Wayland
    toplevel can't be placed or hidden: only its absence picks X11."""
    with mock.patch.dict(
        "os.environ",
        {"WAYLAND_DISPLAY": "wayland-0", "DISPLAY": ":0"},
        clear=True,
    ):
        env = gui_bridge.gui_env(floating=True)
        assert "WAYLAND_DISPLAY" not in env and env["DISPLAY"] == ":0"
        assert gui_bridge.gui_env(floating=False)["WAYLAND_DISPLAY"] == "wayland-0"


def test_a_wayland_only_session_keeps_wayland_for_floating_windows() -> None:
    with mock.patch.dict("os.environ", {"WAYLAND_DISPLAY": "wayland-0"}, clear=True):
        assert gui_bridge.gui_env(floating=True)["WAYLAND_DISPLAY"] == "wayland-0"


def test_runtime_code_has_no_gtk4_or_adwaita_imports() -> None:
    forbidden = (
        'gi.require_version("Gtk"',
        "gi.require_version('Gtk'",
        'gi.require_version("Adw"',
        "gi.require_version('Adw'",
        'gi.require_version("Gdk"',
        "gi.require_version('Gdk'",
        'gi.require_version("Gtk4LayerShell"',
        "gi.require_version('Gtk4LayerShell'",
    )
    roots = [
        REPO / "main.py",
        REPO / "ui",
        REPO / "core",
        REPO / "capture",
        REPO / "plugins_repo",
        REPO / "plugin_system",
        REPO / "platform_backend",
        REPO / "tray",
        REPO / "triggers",
        REPO / "vino_ai",
    ]
    files: list[Path] = []
    for root in roots:
        if root.is_file():
            files.append(root)
        elif root.is_dir():
            files.extend(root.rglob("*.py"))

    offenders: list[str] = []
    for path in files:
        text = path.read_text(encoding="utf-8")
        for needle in forbidden:
            if needle in text:
                offenders.append(f"{path.relative_to(REPO)}: {needle}")
    assert not offenders, f"GTK4 imports found: {offenders}"


def test_ai_bubble_sink_contract() -> None:
    from ui import ai_bubble

    assert callable(getattr(ai_bubble, "replace_selection", None))

    sent: list[dict] = []
    bubble = ai_bubble.ResultBubble("Test")
    bubble._send = sent.append  # type: ignore[method-assign]

    sink = bubble.for_run()
    assert not sink.cancelled()
    sink.push_done(text="Final answer", warning="Truncated")
    assert any(m.get("cmd") == "warn" and m.get("text") == "Truncated" for m in sent)
    assert any(m.get("cmd") == "done" and m.get("text") == "Final answer" for m in sent)

    bubble.restart("Translating…")
    assert sink.cancelled()
    bubble.close()
    assert bubble.for_run().cancelled()
