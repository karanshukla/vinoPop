"""install.sh against a checkout path full of characters the launchers must escape."""

import os
import shutil
import subprocess
import sys
from pathlib import Path

import pytest

pytest.importorskip("gi")
pytest.importorskip("Xlib")
from gi.repository import GLib  # noqa: E402

REPO = Path(__file__).resolve().parent.parent
APP_ID = "io.github.karanshukla.vinoPop"


@pytest.fixture
def installed(tmp_path):
    checkout = tmp_path / 'my $HOME `x` "q" it\'s 100%'
    skip = shutil.ignore_patterns(
        ".git", ".venv", "__pycache__", ".*_cache", "tests", "docs", "target"
    )
    shutil.copytree(REPO, checkout, ignore=skip)

    # The clipboard tools install.sh checks for, and a python reached by a
    # bare name on PATH (VINOPOP_PYTHON=python3.12 style)
    stubs = tmp_path / "stubs"
    stubs.mkdir()
    # pkill: uninstall stops running vinoPops, and must not reach the real one
    for tool in ("xclip", "xdg-open", "wl-copy", "wl-paste", "pkill"):
        (stubs / tool).write_text("#!/bin/sh\n")
        (stubs / tool).chmod(0o755)
    (stubs / "vinopop-test-python").write_text(f'#!/bin/sh\nexec "{sys.executable}" "$@"\n')
    (stubs / "vinopop-test-python").chmod(0o755)
    # install.sh builds the VinoUI frontend when cargo is on PATH: a stub that
    # leaves a placeholder binary where `cargo build --release` would
    (stubs / "cargo").write_text(
        '#!/bin/sh\nfor a; do [ "$prev" = --manifest-path ] && m="$a"; prev="$a"; done\n'
        'd="$(dirname "$m")/target/release"; mkdir -p "$d"\n'
        'printf "#!/bin/sh\\n" > "$d/vinopop-gui"; chmod +x "$d/vinopop-gui"\n'
    )
    (stubs / "cargo").chmod(0o755)

    home = tmp_path / "home"
    home.mkdir()
    env = {
        "HOME": str(home),
        "PATH": f"{stubs}:{os.environ['PATH']}",
        "VINOPOP_PYTHON": "vinopop-test-python",
    }
    subprocess.run(["bash", str(checkout / "install.sh")], env=env, check=True, capture_output=True)
    return checkout, home, stubs


def _exec_argv(desktop_file: Path) -> list[str]:
    kf = GLib.KeyFile()
    kf.load_from_file(str(desktop_file), GLib.KeyFileFlags.NONE)
    _, argv = GLib.shell_parse_argv(kf.get_string("Desktop Entry", "Exec").replace("%%", "%"))
    return argv


def test_desktop_exec_lines_survive_special_characters(installed):
    checkout, home, stubs = installed
    command = [str(stubs / "vinopop-test-python"), str(checkout / "vinopop")]
    assert _exec_argv(home / ".config/autostart/vinopop.desktop") == command
    # The app menu opens Settings; login doesn't
    launcher = home / f".local/share/applications/{APP_ID}.desktop"
    assert _exec_argv(launcher) == [*command, "--settings"]


def test_autostart_icon_is_the_installed_one(installed):
    _, home, _ = installed
    text = (home / ".config/autostart/vinopop.desktop").read_text()
    assert f"Icon={APP_ID}\n" in text
    assert (home / f".local/share/icons/hicolor/scalable/apps/{APP_ID}.svg").is_file()


def test_sh_launcher_runs_from_the_odd_path(installed):
    _, home, _ = installed
    out = subprocess.run(
        [str(home / ".local/bin/vinopop"), "--version"],
        check=True,
        capture_output=True,
        text=True,
    )
    assert out.stdout.startswith("vinopop ")


def test_uninstall_purge_leaves_nothing_behind(installed):
    checkout, home, stubs = installed
    env = {
        "HOME": str(home),
        "PATH": f"{stubs}:{os.environ['PATH']}",
        "VINOPOP_PYTHON": "vinopop-test-python",
    }
    subprocess.run(
        ["bash", str(checkout / "install.sh"), "--uninstall", "--purge", "--yes"],
        env=env,
        check=True,
        capture_output=True,
    )
    # update-desktop-database's index of every app's launchers isn't ours to
    # delete, but it mustn't still point at vinoPop
    mime_cache = home / ".local/share/applications/mimeinfo.cache"
    if mime_cache.exists():
        assert APP_ID not in mime_cache.read_text()
    # KDE's service cache (kbuildsycoca6) is the desktop's, rebuilt without vinoPop
    leftover = sorted(
        str(p.relative_to(home))
        for p in home.rglob("*")
        if not p.is_dir() and p != mime_cache and not p.name.startswith("ksycoca")
    )
    assert leftover == []


def test_appstream_metainfo_is_installed_for_the_launcher(installed):
    _, home, _ = installed
    import xml.etree.ElementTree as ET

    root = ET.parse(home / f".local/share/metainfo/{APP_ID}.metainfo.xml").getroot()
    assert root.findtext("id") == APP_ID
    assert root.findtext("launchable") == f"{APP_ID}.desktop"


def test_a_checkout_install_replaces_a_release_one(installed):
    checkout, home, stubs = installed
    root = home / ".local/share/vinopop"
    (root / "v0.9.7").mkdir(parents=True)
    (root / "app").symlink_to("v0.9.7")
    (root / "venv").mkdir()
    (root / "snippets.json").write_text("{}")
    upgrade = home / ".local/bin/vinopop-upgrade"
    upgrade.write_text("#!/bin/sh\n")
    env = {
        "HOME": str(home),
        "PATH": f"{stubs}:{os.environ['PATH']}",
        "VINOPOP_PYTHON": "vinopop-test-python",
    }
    subprocess.run(["bash", str(checkout / "install.sh")], env=env, check=True, capture_output=True)
    assert not (root / "app").is_symlink()
    assert not (root / "v0.9.7").exists()
    assert not upgrade.exists()
    # Not the release's to take: user data, and the venv VINOPOP_PYTHON can reuse.
    assert (root / "venv").is_dir()
    assert (root / "snippets.json").is_file()


def test_without_the_frontend_or_cargo_it_stops_and_says_why(tmp_path):
    checkout = tmp_path / "checkout"
    skip = shutil.ignore_patterns(
        ".git", ".venv", "__pycache__", ".*_cache", "tests", "docs", "target"
    )
    shutil.copytree(REPO, checkout, ignore=skip)
    stubs = tmp_path / "stubs"
    stubs.mkdir()
    for tool in ("xclip", "xdg-open", "wl-copy", "wl-paste", "pkill"):
        (stubs / tool).write_text("#!/bin/sh\n")
        (stubs / tool).chmod(0o755)
    (stubs / "vinopop-test-python").write_text(f'#!/bin/sh\nexec "{sys.executable}" "$@"\n')
    (stubs / "vinopop-test-python").chmod(0o755)
    no_cargo = [d for d in os.environ["PATH"].split(os.pathsep) if not (Path(d) / "cargo").exists()]
    home = tmp_path / "home"
    home.mkdir()
    env = {
        "HOME": str(home),
        "PATH": os.pathsep.join([str(stubs), *no_cargo]),
        "VINOPOP_PYTHON": "vinopop-test-python",
    }
    result = subprocess.run(
        ["bash", str(checkout / "install.sh")], env=env, capture_output=True, text=True
    )
    assert result.returncode == 1
    assert "missing vinopop-gui" in result.stdout
    # No launchers that would start a vinoPop with no windows.
    assert not (home / ".local/share/applications" / f"{APP_ID}.desktop").exists()
