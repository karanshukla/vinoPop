"""Region selector for Screen OCR backed by VinoUI (`vinopop-gui ocr-select`).

Zero GTK4/GDK/GdkPixbuf/Gtk4LayerShell dependencies. Grabs the screen with
spectacle, grim, maim, or the XDG Screenshot portal, then launches the VinoUI
fullscreen overlay which lets the user drag a crop rectangle and writes the
cropped PNG directly.
"""

from __future__ import annotations

import os
import shutil
import subprocess
import tempfile
import threading
from pathlib import Path

from core.xdg_paths import make_private
from ui.gui_bridge import run_dialog


def _grabbers() -> list[str]:
    tools = [t for t in ("spectacle", "grim") if shutil.which(t)]
    if not os.environ.get("WAYLAND_DISPLAY") and shutil.which("maim"):
        tools.append("maim")
    try:
        from capture import portal_screenshot

        if portal_screenshot.available():
            tools.append("portal")
    except Exception:
        pass
    return tools


def _grabber() -> str | None:
    tools = _grabbers()
    return tools[0] if tools else None


def monitor_count() -> int:
    return 1


def pointer_hint() -> tuple[int, int, bool] | None:
    try:
        from platform_backend import get_backend

        backend = get_backend()
        x, y = backend.pointer_position()
        return x, y, backend.pointer_is_logical
    except Exception as exc:
        print(f"[ocr] no pointer position, grabbing the whole desktop: {exc}")
        return None


def pick_monitor(_pointer: tuple[int, int, bool] | None):
    return None


def _capture_argv(tool: str, path: str, monitor=None) -> list[str]:
    if monitor is None:
        return {
            "spectacle": ["spectacle", "-f", "-b", "-n", "-o", path],
            "grim": ["grim", path],
            "maim": ["maim", path],
        }[tool]
    g = monitor.get_geometry()
    if tool == "spectacle":
        return ["spectacle", "-m", "-b", "-n", "-o", path]
    if tool == "grim":
        connector = monitor.get_connector() if hasattr(monitor, "get_connector") else None
        if connector:
            return ["grim", "-o", connector, path]
        return ["grim", "-g", f"{g.x},{g.y} {g.width}x{g.height}", path]
    s = max(1, int(monitor.get_scale_factor()))
    return ["maim", "-g", f"{g.width * s}x{g.height * s}+{g.x * s}+{g.y * s}", path]


def _grab_with(tool: str, monitor=None) -> str | None:
    fd, path = tempfile.mkstemp(prefix="vinopop-ocr-shot-", suffix=".png")
    os.close(fd)
    make_private(Path(path))
    try:
        proc = subprocess.run(
            _capture_argv(tool, path, monitor),
            capture_output=True,
            timeout=10,
            check=False,
        )
        if proc.returncode == 0 and os.path.isfile(path) and os.path.getsize(path) > 0:
            return path
    except Exception:
        pass
    try:
        os.unlink(path)
    except OSError:
        pass
    return None


def grab(monitor=None) -> str | None:
    for tool in _grabbers():
        if tool == "portal":
            from capture import portal_screenshot

            path = portal_screenshot.screenshot(interactive=False, timeout_s=15)
        else:
            path = _grab_with(tool, monitor)
        if path:
            return path
    return None


_capture_fullscreen = grab


_last_error: Exception | None = None


def consume_last_error() -> Exception | None:
    """Return and clear the last overlay failure (None if user cancelled cleanly)."""
    global _last_error
    err, _last_error = _last_error, None
    return err


def show(shot_path: str, callback, monitor=None) -> None:
    """Launch `vinopop-gui ocr-select` on a background thread and invoke callback(crop_path|None)."""
    del monitor
    global _last_error
    _last_error = None

    def _run() -> None:
        global _last_error
        fd, crop_path = tempfile.mkstemp(prefix="vinopop-ocr-crop-", suffix=".png")
        os.close(fd)
        make_private(Path(crop_path))
        result_path: str | None = None
        try:
            res = run_dialog(
                ["ocr-select", "--image", shot_path, "--output", crop_path],
                raise_on_error=True,
            )
            if res and os.path.isfile(crop_path) and os.path.getsize(crop_path) > 0:
                result_path = crop_path
            else:
                try:
                    os.unlink(crop_path)
                except OSError:
                    pass
        except Exception as exc:  # noqa: BLE001
            _last_error = exc
            try:
                os.unlink(crop_path)
            except OSError:
                pass
        finally:
            try:
                os.unlink(shot_path)
            except OSError:
                pass
        try:
            callback(result_path)
        except Exception as exc:
            print(f"[ocr] selector callback error: {exc}")

    threading.Thread(target=_run, daemon=True, name="vinopop-ocr-select").start()


def select_and_capture(callback) -> bool:
    shot = grab()
    if not shot:
        return False
    show(shot, callback)
    return True


def available() -> bool:
    return _grabber() is not None
