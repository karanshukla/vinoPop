"""get.sh against a file:// release built from this tree: install, upgrade, refusal."""

import hashlib
import os
import platform
import shutil
import subprocess
import sys
import tarfile
import zipfile
from pathlib import Path

import pytest

pytest.importorskip("Xlib")

REPO = Path(__file__).resolve().parent.parent
# The frontend release.yml builds, for this machine; a placeholder here.
GUI_ASSET = f"vinopop-gui-{platform.machine()}-linux"
PREBUILT_GUI = b"#!/bin/sh\necho prebuilt\n"


def _release(tmp_path: Path, tag: str) -> Path:
    """A release directory as release.yml makes one: tarball, get.sh, SHA256SUMS."""
    tree = tmp_path / f"tree-{tag}" / f"vinopop-{tag}"
    skip = shutil.ignore_patterns(
        ".git", ".venv", "__pycache__", ".*_cache", "tests", "docs", "target"
    )
    shutil.copytree(REPO, tree, ignore=skip)
    (tree / "VERSION").write_text(tag)
    rel = tmp_path / f"release-{tag}"
    rel.mkdir()
    with tarfile.open(rel / f"vinopop-{tag}.tar.gz", "w:gz") as tar:
        tar.add(tree, arcname=tree.name)
    shutil.copy(REPO / "get.sh", rel / "get.sh")
    (rel / GUI_ASSET).write_bytes(PREBUILT_GUI)
    sums = [
        f"{hashlib.sha256(p.read_bytes()).hexdigest()}  {p.name}" for p in sorted(rel.iterdir())
    ]
    (rel / "SHA256SUMS").write_text("\n".join(sums) + "\n")
    return rel


@pytest.fixture
def env(tmp_path):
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
    return {
        "HOME": str(home),
        "PATH": f"{stubs}:{os.environ['PATH']}",
        "VINOPOP_PYTHON": "vinopop-test-python",
    }


def _get(rel: Path, env: dict, *args: str) -> subprocess.CompletedProcess:
    return subprocess.run(
        ["bash", str(REPO / "get.sh"), *args],
        env={**env, "VINOPOP_RELEASE_BASE": f"file://{rel}"},
        stdin=subprocess.DEVNULL,
        capture_output=True,
        text=True,
    )


def test_installs_behind_a_link_and_upgrades_by_moving_it(tmp_path, env):
    home = Path(env["HOME"])
    root = home / ".local/share/vinopop"
    first = _get(_release(tmp_path, "v9.9.0"), env, "v9.9.0")
    assert first.returncode == 0, first.stderr
    assert os.readlink(root / "app") == "v9.9.0"
    assert (root / "app/VERSION").read_text() == "v9.9.0"
    # The launchers run the link, not the versioned directory.
    launcher = (
        home / ".local/share/applications/io.github.karanshukla.vinoPop.desktop"
    ).read_text()
    assert str(root / "app") in launcher and "v9.9.0" not in launcher
    upgrade = home / ".local/bin/vinopop-upgrade"
    assert upgrade.read_bytes() == (REPO / "get.sh").read_bytes()

    second = _get(_release(tmp_path, "v9.10.0"), env, "v9.10.0")
    assert second.returncode == 0, second.stderr
    assert os.readlink(root / "app") == "v9.10.0"
    # The release a running vinoPop still has open stays until the next one.
    assert (root / "v9.9.0").is_dir()
    third = _get(_release(tmp_path, "v9.11.0"), env, "v9.11.0")
    assert third.returncode == 0, third.stderr
    assert not (root / "v9.9.0").exists() and (root / "v9.10.0").is_dir()


def test_a_tampered_tarball_changes_nothing(tmp_path, env):
    rel = _release(tmp_path, "v9.9.0")
    with open(rel / "vinopop-v9.9.0.tar.gz", "ab") as f:
        f.write(b"x")
    result = _get(rel, env, "v9.9.0")
    assert result.returncode == 1
    assert "doesn't match the release's SHA256SUMS" in result.stderr
    assert not (Path(env["HOME"]) / ".local/share/vinopop").exists()


def test_installs_the_prebuilt_frontend_instead_of_building_it(tmp_path, env):
    result = _get(_release(tmp_path, "v9.9.0"), env, "v9.9.0")
    assert result.returncode == 0, result.stderr
    assert (Path(env["HOME"]) / ".local/bin/vinopop-gui").read_bytes() == PREBUILT_GUI
    assert "building VinoUI frontend" not in result.stdout


def _get_without_frontend(tmp_path: Path, rel: Path, env: dict) -> subprocess.CompletedProcess:
    """Run get.sh as 1.8.4's was: it never looks for the frontend."""
    script = (REPO / "get.sh").read_text()
    old = script.replace('fetch "$gui"\n', 'gui=""\n')
    assert old != script
    (tmp_path / "old-get.sh").write_text(old)
    return subprocess.run(
        ["bash", str(tmp_path / "old-get.sh"), "v9.9.0"],
        env={**env, "VINOPOP_RELEASE_BASE": f"file://{rel}"},
        stdin=subprocess.DEVNULL,
        capture_output=True,
        text=True,
    )


def test_an_upgrader_that_skips_the_frontend_still_gets_it(tmp_path, env):
    result = _get_without_frontend(tmp_path, _release(tmp_path, "v9.9.0"), env)
    assert result.returncode == 0, result.stdout + result.stderr
    assert (Path(env["HOME"]) / ".local/bin/vinopop-gui").read_bytes() == PREBUILT_GUI
    assert "building VinoUI frontend" not in result.stdout


def test_a_tampered_frontend_is_not_installed_by_install_sh_either(tmp_path, env):
    rel = _release(tmp_path, "v9.9.0")
    with open(rel / GUI_ASSET, "ab") as f:
        f.write(b"x")
    result = _get_without_frontend(tmp_path, rel, env)
    assert "could not download vinopop-gui" in result.stdout
    # The stub cargo builds one instead; the tampered download is dropped.
    assert b"prebuilt" not in (Path(env["HOME"]) / ".local/bin/vinopop-gui").read_bytes()


def test_a_tampered_frontend_changes_nothing(tmp_path, env):
    rel = _release(tmp_path, "v9.9.0")
    with open(rel / GUI_ASSET, "ab") as f:
        f.write(b"x")
    result = _get(rel, env, "v9.9.0")
    assert result.returncode == 1
    assert "doesn't match the release's SHA256SUMS" in result.stderr
    assert not (Path(env["HOME"]) / ".local/share/vinopop").exists()


@pytest.mark.parametrize("flag", ["--help", "-h"])
@pytest.mark.parametrize("piped", [False, True], ids=["file", "piped"])
def test_help_lists_the_options_and_changes_nothing(tmp_path, env, flag, piped):
    stubs = tmp_path / "stubs"
    fetched = tmp_path / "fetched"
    (stubs / "curl").write_text(f'#!/bin/sh\ntouch "{fetched}"\nexit 1\n')
    (stubs / "curl").chmod(0o755)
    # Help comes before the root check.
    (stubs / "id").write_text("#!/bin/sh\necho 0\n")
    (stubs / "id").chmod(0o755)
    args = ["bash", "-s", "--"] if piped else ["bash", str(REPO / "get.sh")]
    result = subprocess.run(
        [*args, "--uninstall", "--bogus", flag],
        input=(REPO / "get.sh").read_text() if piped else "",
        env=env,
        capture_output=True,
        text=True,
    )
    assert result.returncode == 0, result.stderr
    for option in ("vN.N.N", "--with-ai", "--uninstall", "--purge", "--help"):
        assert option in result.stdout
    assert not fetched.exists()
    assert list(Path(env["HOME"]).iterdir()) == []


def test_a_malformed_tag_is_refused(tmp_path, env):
    result = _get(tmp_path, env, "v1;rm")
    assert result.returncode == 1
    assert "not a release tag" in result.stderr


def test_uninstall_deletes_the_model_even_from_an_older_release(tmp_path, env):
    home = Path(env["HOME"])
    root = home / ".local/share/vinopop"
    assert _get(_release(tmp_path, "v9.9.0"), env, "v9.9.0").returncode == 0
    # An older release's install.sh --uninstall kept the model (and here does
    # nothing at all, so no real vinoPop gets stopped).
    (root / "app/install.sh").write_text("#!/bin/sh\nexit 0\n")
    (root / "models/gemma-4-E2B-it-int4-cw-ov").mkdir(parents=True)
    (home / ".cache/vinopop/ov-cache/llm").mkdir(parents=True)
    (home / ".cache/vinopop/clipboard").mkdir(parents=True)
    result = _get(tmp_path, env, "--uninstall")
    assert result.returncode == 0, result.stderr
    assert not (root / "models").exists() and not (root / "app").exists()
    assert not (home / ".cache/vinopop/ov-cache").exists()
    assert (home / ".cache/vinopop/clipboard").is_dir()


def _wheel(folder: Path, name: str, module: str, files: dict[str, str]) -> None:
    """A minimal pure-Python wheel pip can install offline."""
    info = f"{name}-99.0.dist-info"
    entries = {f"{module}/{path}": text for path, text in files.items()} | {
        f"{info}/METADATA": f"Metadata-Version: 2.1\nName: {name}\nVersion: 99.0\n",
        f"{info}/WHEEL": "Wheel-Version: 1.0\nRoot-Is-Purelib: true\nTag: py3-none-any\n",
    }
    entries[f"{info}/RECORD"] = "".join(f"{path},,\n" for path in entries)
    with zipfile.ZipFile(folder / f"{name}-99.0-py3-none-any.whl", "w") as wheel:
        for path, text in entries.items():
            wheel.writestr(path, text)


@pytest.fixture
def image_env(tmp_path, env):
    """`env` on an image-based distro: a read-only /usr, and wheels in place of PyPI."""
    findmnt = tmp_path / "stubs/findmnt"
    findmnt.write_text("#!/bin/sh\necho ro,relatime\n")
    findmnt.chmod(0o755)
    wheels = tmp_path / "wheels"
    wheels.mkdir()
    qt = {"__init__.py": "", "QtWidgets.py": "", "QtSvg.py": ""}
    _wheel(wheels, "pyside6_essentials", "PySide6", qt)
    _wheel(wheels, "python_xlib", "Xlib", {"__init__.py": ""})
    del env["VINOPOP_PYTHON"]
    return {**env, "PIP_NO_INDEX": "1", "PIP_FIND_LINKS": str(wheels)}


needs_bare_python = pytest.mark.skipif(
    subprocess.run(
        ["/usr/bin/python3", "-c", "import ensurepip, sys; sys.exit(sys.version_info < (3, 11))"],
        capture_output=True,
    ).returncode
    != 0
    or subprocess.run(["/usr/bin/python3", "-c", "import PySide6"], capture_output=True).returncode
    == 0,
    reason="needs a system Python with ensurepip and without PySide6",
)


@needs_bare_python
def test_an_image_based_distro_gets_the_missing_python_packages_in_a_venv(tmp_path, image_env):
    home = Path(image_env["HOME"])
    venv = home / ".local/share/vinopop/venv"
    result = _get(_release(tmp_path, "v9.9.0"), image_env, "v9.9.0")
    assert result.returncode == 0, result.stdout + result.stderr
    assert list(venv.glob("lib/python*/site-packages/PySide6"))
    assert "PySide6 is not installed" not in result.stdout
    assert f"{venv}/bin/python" in (home / ".local/bin/vinopop").read_text()
    # That venv isn't the offline AI, so an upgrade doesn't install it.
    again = _get(_release(tmp_path, "v9.10.0"), image_env, "v9.10.0")
    assert again.returncode == 0, again.stdout + again.stderr
    assert "Offline AI" not in again.stdout


@needs_bare_python
def test_a_venv_from_an_older_python_is_started_over(tmp_path, image_env):
    venv = Path(image_env["HOME"]) / ".local/share/vinopop/venv"
    assert _get(_release(tmp_path, "v9.9.0"), image_env, "v9.9.0").returncode == 0
    (current,) = venv.glob("lib/python*")
    current.rename(venv / "lib/python3.10")
    result = _get(_release(tmp_path, "v9.10.0"), image_env, "v9.10.0")
    assert result.returncode == 0, result.stdout + result.stderr
    assert (current / "site-packages/PySide6").is_dir()
    assert not (venv / "lib/python3.10").exists()


def test_a_normal_distro_gets_no_venv(tmp_path, env):
    result = _get(_release(tmp_path, "v9.9.0"), env, "v9.9.0")
    assert result.returncode == 0, result.stderr
    assert not (Path(env["HOME"]) / ".local/share/vinopop/venv").exists()
