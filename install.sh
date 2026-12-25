#!/usr/bin/env bash
# vinoPop installer - sets up autostart for the current user.
# Usage: bash install.sh                          # install
#        bash install.sh --no-gui                 # only the vinopop command: no popup,
#                                                 # tray, app menu or autostart entry
#        bash install.sh --gui                    # add them to a --no-gui install
#                                                 # (with neither, a re-run keeps what's there)
#        bash install.sh --uninstall              # remove launchers and the AI model,
#                                                 # list what's left
#        bash install.sh --uninstall --purge      # and delete that too (asks first;
#                                                 # --yes to skip the question)

set -euo pipefail

REPO_DIR="$(cd "$(dirname "$0")" && pwd)"
APP_ID="io.github.karanshukla.vinoPop"
CONFIG_HOME="${XDG_CONFIG_HOME:-$HOME/.config}"
DATA_HOME="${XDG_DATA_HOME:-$HOME/.local/share}"
CACHE_HOME="${XDG_CACHE_HOME:-$HOME/.cache}"
STATE_HOME="${XDG_STATE_HOME:-$HOME/.local/state}"
SHORTCUTS_FILE="$CONFIG_HOME/kglobalshortcutsrc"
INTEL_DIR="$HOME/intel"
AUTOSTART_DIR="$CONFIG_HOME/autostart"
AUTOSTART_FILE="$AUTOSTART_DIR/vinopop.desktop"
APPS_DIR="$DATA_HOME/applications"
APP_FILE="$APPS_DIR/${APP_ID}.desktop"
ICON_DIR="$DATA_HOME/icons/hicolor/scalable/apps"
ICON_FILE="$ICON_DIR/${APP_ID}.svg"
METAINFO_DIR="$DATA_HOME/metainfo"
METAINFO_FILE="$METAINFO_DIR/${APP_ID}.metainfo.xml"
# Files left behind by older installs (short-name launcher, and the
# pre-rename LinuxPop launcher, autostart entry and icon) to clean up.
LEGACY_FILES=(
    "$APPS_DIR/vinopop.desktop"
    "$APPS_DIR/linuxpop.desktop"
    "$APPS_DIR/io.github.GaimsDevSoftware.LinuxPop.desktop"
    "$AUTOSTART_DIR/linuxpop.desktop"
    "$ICON_DIR/io.github.GaimsDevSoftware.LinuxPop.svg"
)
PLUGIN_DIR="$CONFIG_HOME/vinopop/plugins"
BIN_HOME="${XDG_BIN_HOME:-$HOME/.local/bin}"
BIN_FILE="$BIN_HOME/vinopop"
GUI_BIN_FILE="$BIN_HOME/vinopop-gui"
# The interpreter the launchers run. The offline-AI packages usually live
# in a venv, and /usr/bin/python3 can't see them, so prefer one.
if [[ -n "${VINOPOP_PYTHON:-}" ]]; then
    # A bare name (python3.12) is looked up on PATH: the launchers need a path
    PYTHON="$(command -v -- "$VINOPOP_PYTHON" || echo "$VINOPOP_PYTHON")"
elif [[ -x "$REPO_DIR/.venv/bin/python" ]]; then
    PYTHON="$REPO_DIR/.venv/bin/python"
else
    # The distro's own python3 has gi; Homebrew's (Bluefin, Aurora) can come
    # first on PATH and has none.
    if [[ -x /usr/bin/python3 ]]; then
        PYTHON=/usr/bin/python3
    else
        PYTHON="$(command -v python3 || true)"
    fi
fi
has() { command -v "$1" >/dev/null 2>&1; }

# Everything of vinoPop's that isn't the command.
remove_gui() {
    if [[ -f "$AUTOSTART_FILE" ]]; then
        rm -v "$AUTOSTART_FILE"
        echo "[install] vinoPop removed from autostart"
    fi
    for f in "$APP_FILE" "${LEGACY_FILES[@]}"; do
        if [[ -f "$f" ]]; then
            rm -v "$f"
        fi
    done
    update-desktop-database "$APPS_DIR" 2>/dev/null || true
    if [[ -f "$ICON_FILE" ]]; then
        rm -v "$ICON_FILE"
    fi
    if [[ -f "$METAINFO_FILE" ]]; then
        rm -v "$METAINFO_FILE"
    fi
    if [[ -f "$GUI_BIN_FILE" ]]; then
        rm -v "$GUI_BIN_FILE"
    fi
    if has kbuildsycoca6; then kbuildsycoca6 >/dev/null 2>&1 || true; fi
    pkill -x vinopop 2>/dev/null || true
    pkill -i -f "python[0-9.]* .*(vinopop|linuxpop)/main\.py" 2>/dev/null || true
    pkill -f -- "${REPO_DIR}/main\.py" 2>/dev/null || true
    echo "[install] any running instances stopped"
}

uninstall() {
    if [[ -f "$BIN_FILE" ]] && grep -q "vinoPop launcher" "$BIN_FILE"; then
        rm -v "$BIN_FILE"
    fi
    remove_gui
}

# The keys of the [vinopop] group in kglobalshortcutsrc (KDE's global
# shortcuts), one per line; nothing when there's no such group.
shortcut_keys() {
    [[ -f "$SHORTCUTS_FILE" ]] || return 0
    awk -F= '/^\[/ { in_group = ($0 == "[vinopop]"); next }
             in_group && NF > 1 { print $1 }' "$SHORTCUTS_FILE"
}

# ~/intel is OpenVINO's, shared with every OpenVINO tool. It's only ours to
# delete when all it holds is the telemetry files OpenVINO writes there.
intel_is_telemetry_only() {
    local f
    [[ -d "$INTEL_DIR" ]] || return 1
    for f in "$INTEL_DIR"/* "$INTEL_DIR"/.[!.]*; do
        [[ -e "$f" ]] || continue
        case "${f##*/}" in
            openvino_telemetry | openvino_ga_cid | openvino_ga_uid | stats) [[ -f "$f" ]] || return 1 ;;
            *) return 1 ;;
        esac
    done
}

# The offline AI model (4-5 GB each, both Gemma models can be there) and the
# OpenVINO compile caches built from it go with a plain uninstall. Only those
# two folders: $CACHE_HOME/vinopop also holds the clipboard history, and
# $DATA_HOME/vinopop is the release install's root.
remove_models() {
    local dir
    for dir in "$DATA_HOME/vinopop/models" "$CACHE_HOME/vinopop/ov-cache"; do
        [[ -e "$dir" ]] || continue
        echo "[install] removing $(du -sh -- "$dir" 2>/dev/null | cut -f1)	$dir"
        rm -rf -- "$dir"
    done
}

# What --uninstall leaves: settings, plugins, snippets, clipboard history.
# Prints them; with --purge, deletes them.
leftovers() {
    local purge="$1" assume_yes="$2" found=() dir keys key answer
    for dir in "$CONFIG_HOME/vinopop" "$CACHE_HOME/vinopop" "$DATA_HOME/vinopop" "$STATE_HOME/vinopop"; do
        [[ -e "$dir" ]] && found+=("$dir")
    done
    intel_is_telemetry_only && found+=("$INTEL_DIR")
    keys="$(shortcut_keys)"
    if [[ ${#found[@]} -eq 0 && -z "$keys" ]]; then
        echo "[install] nothing else of vinoPop's is left"
        return 0
    fi
    echo "[install] left behind (settings, snippets, clipboard history):"
    for dir in "${found[@]}"; do
        echo "[install]   $(du -sh -- "$dir" 2>/dev/null | cut -f1)	$dir"
    done
    if [[ -n "$keys" ]]; then
        echo "[install]   the [vinopop] shortcuts in $SHORTCUTS_FILE"
    fi
    if [[ -d "$CACHE_HOME/vinospeak" ]]; then
        echo "[install] kept: $CACHE_HOME/vinospeak (the read-aloud voice, shared with vinoSpeak)"
    fi
    if [[ "$purge" != true ]]; then
        echo "[install] to delete them too: bash $0 --uninstall --purge"
        return 0
    fi
    if [[ "$assume_yes" != true ]]; then
        if [[ ! -t 0 ]]; then
            echo "[install] not deleting without a terminal to confirm; add --yes"
            return 1
        fi
        read -r -p "[install] delete all of this? [y/N] " answer
        if [[ "${answer,,}" != y && "${answer,,}" != yes ]]; then
            echo "[install] kept"
            return 0
        fi
    fi
    for dir in "${found[@]}"; do
        rm -rf -- "$dir"
        echo "[install] removed $dir"
    done
    if [[ -n "$keys" ]]; then
        # A running kglobalaccel holds them in memory and would write them
        # back, so unregister them there first.
        if has gdbus; then
            while IFS= read -r key; do
                [[ "$key" == _k_friendly_name ]] && continue
                gdbus call --session --dest org.kde.kglobalaccel --object-path /kglobalaccel \
                    --method org.kde.KGlobalAccel.unregister vinopop "$key" >/dev/null 2>&1 || true
            done <<<"$keys"
        fi
        if has kwriteconfig6; then
            while IFS= read -r key; do
                kwriteconfig6 --file "$SHORTCUTS_FILE" --group vinopop --key "$key" --delete
            done <<<"$keys"
            echo "[install] removed the [vinopop] shortcuts from $SHORTCUTS_FILE"
        else
            echo "[install] no kwriteconfig6: delete the [vinopop] group from $SHORTCUTS_FILE by hand"
        fi
    fi
}

mode=install purge=false assume_yes=false gui=""
for arg in "$@"; do
    case "$arg" in
        --uninstall | -u) mode=uninstall ;;
        --purge) purge=true ;;
        --yes | -y) assume_yes=true ;;
        --gui) gui=true ;;
        --no-gui) gui=false ;;
    esac
done
if [[ "$mode" == uninstall ]]; then
    uninstall
    remove_models
    leftovers "$purge" "$assume_yes" || exit 1
    exit 0
elif $purge || $assume_yes; then
    echo "[install] --purge and --yes only go with --uninstall"
    exit 2
fi

if [[ -z "$gui" ]]; then
    gui=true
    if grep -qs "VINOPOP_NO_GUI" "$BIN_FILE"; then gui=false; fi
fi

# Single quotes for sh, with any ' closed and reopened.
sh_quote() { printf "'%s'" "${1//\'/\'\\\'\'}"; }

# `vinopop` on PATH, with the same interpreter the launchers use.
write_command() {
    mkdir -p "$(dirname "$BIN_FILE")"
    {
        echo "#!/bin/sh"
        echo "# vinoPop launcher, written by install.sh; --uninstall removes it."
        if ! $gui; then echo "export VINOPOP_NO_GUI=1"; fi
        echo "exec $(sh_quote "$PYTHON") $(sh_quote "$REPO_DIR/vinopop") \"\$@\""
    } > "$BIN_FILE"
    chmod 755 "$BIN_FILE"
}

# From a checkout over a release install (get.sh): the release's files stay
# in $RELEASE_ROOT, its app link is what says "release" to vinoPilot, and its
# vinopop-upgrade would switch back. The rest of $RELEASE_ROOT is user data,
# and the offline-AI venv is kept for VINOPOP_PYTHON.
drop_release_install() {
    local RELEASE_ROOT="$DATA_HOME/vinopop"
    case "$REPO_DIR/" in
        "$RELEASE_ROOT/"*) ;;
        *)
            if [[ -L "$RELEASE_ROOT/app" ]]; then
                rm -f "$RELEASE_ROOT/app"
                rm -rf "$RELEASE_ROOT"/v[0-9]*
                echo "[install] removed the release install in $RELEASE_ROOT (kept its venv, if any)"
            fi
            rm -f "${XDG_BIN_HOME:-$HOME/.local/bin}/vinopop-upgrade"
            ;;
    esac
}

# The command alone needs Python and the AI packages, and nothing of the desktop.
if ! $gui; then
    if [[ ! -x "$PYTHON" ]] ||
        ! "$PYTHON" -c "import sys; sys.exit(sys.version_info < (3, 11))" 2>/dev/null; then
        echo "[install] vinoPop needs Python 3.11 or newer, and ${PYTHON:-python3} isn't one"
        exit 1
    fi
    if [[ -f "$GUI_BIN_FILE" || -f "$APP_FILE" || -f "$AUTOSTART_FILE" ]]; then remove_gui; fi
    write_command
    drop_release_install
    echo "[install] command written to $BIN_FILE, without the popup and tray"
    if ! "$PYTHON" -c "from importlib.util import find_spec as f; import sys; sys.exit(not (f('openvino') and f('openvino_genai')))" 2>/dev/null; then
        echo "[install] note: the AI packages are missing, and every command needs them: pip install -r $REPO_DIR/requirements-ai.txt (into .venv here, then run this again)"
    fi
    case ":$PATH:" in
        *":$(dirname "$BIN_FILE"):"*) echo "[install] try: vinopop explain 'tar -xzf a.tgz'" ;;
        *) echo "[install] $(dirname "$BIN_FILE") is not on your PATH; add it to run vinopop by name" ;;
    esac
    exit 0
fi

# Which backend this session will get; same rule as platform_backend.detect().
# "unknown" when run with no desktop session (e.g. over ssh).
session_backend() {
    local forced="${VINOPOP_BACKEND:-}" session="${XDG_SESSION_TYPE:-}" desktop="${XDG_CURRENT_DESKTOP:-}"
    forced="${forced,,}"
    if [[ "$forced" == "x11" || "$forced" == "wayland_kde" ]]; then
        echo "$forced"
    elif [[ -z "${WAYLAND_DISPLAY:-}" && -z "${DISPLAY:-}" ]]; then
        echo "unknown"
    elif [[ -n "${WAYLAND_DISPLAY:-}" && ( -z "${DISPLAY:-}" || "${session,,}" == "wayland" ) \
            && ":${desktop^^}:" == *":KDE:"* ]]; then
        echo "wayland_kde"
    else
        echo "x11"
    fi
}

# fedora, arch, debian, suse or other, from /etc/os-release; picks the
# install hints. Same families as core/distro.py.
distro_family() {
    local ids=""
    if [[ -r /etc/os-release ]]; then
        # shellcheck source=/dev/null
        ids="$(. /etc/os-release && echo "${ID:-} ${ID_LIKE:-}")"
    fi
    case " ${ids,,} " in
        *" fedora "* | *" rhel "*) echo fedora ;;
        *" arch "*) echo arch ;;
        *" debian "* | *" ubuntu "*) echo debian ;;
        *" suse "* | *" opensuse "* | *" opensuse-"*) echo suse ;;
        *) echo other ;;
    esac
}
family="$(distro_family)"

# ostree (Fedora Silverblue, Kinoite, Bazzite; also Endless OS),
# transactional (openSUSE Aeon, MicroOS), read-only (any other read-only
# /usr: SteamOS, Vanilla OS) or nothing. On those /usr is read-only:
# packages go into a new deployment and need a reboot, so the hints change.
# vinoPop itself installs into $HOME either way. Same checks as
# core/distro.py's immutable().
image_kind() {
    if [[ -e /run/ostree-booted ]]; then
        echo ostree
    elif findmnt -no OPTIONS -T /usr 2>/dev/null | tr , '\n' | grep -qx ro; then
        if [[ -x /usr/sbin/transactional-update ]]; then
            echo transactional
        else
            echo read-only
        fi
    fi
}
image="$(image_kind)"

# The distro's package names for a dependency.
pkg() {
    case "$family:$1" in
        arch:pyside6) echo "pyside6" ;;
        debian:pyside6) echo "python3-pyside6.qtwidgets python3-pyside6.qtsvg" ;;
        *:pyside6) echo "python3-pyside6" ;;
        arch:python3) echo "python" ;;
        arch:xlib) echo "python-xlib" ;;
        suse:xlib) echo "python3-python-xlib" ;;
        *:xlib) echo "python3-xlib" ;;
        arch:dbus) echo "python-dbus" ;;
        suse:dbus) echo "python3-dbus-python" ;;
        *:dbus) echo "python3-dbus" ;;
        *) echo "$1" ;;
    esac
}

# The command that installs the given packages on this distro.
hint() {
    case "$image:$family" in
        # ostree isn't always Fedora: Endless OS has no rpm-ostree.
        ostree:fedora) echo "rpm-ostree install $*, then reboot" ;;
        transactional:*) echo "sudo transactional-update pkg install $*, then reboot" ;;
        ostree:* | read-only:*) echo "install $* with your distro's image tool (/usr is read-only)" ;;
        *:fedora) echo "sudo dnf install $*" ;;
        *:arch) echo "sudo pacman -S --needed $*" ;;
        *:debian) echo "sudo apt-get install -y $*" ;;
        *:suse) echo "sudo zypper install $*" ;;
        *) echo "install with your package manager (see README.md): $*" ;;
    esac
}

# Verify dependencies
echo "[install] checking dependencies..."
backend="$(session_backend)"
missing=()
notes=()
clipboard_either=false
if [[ ! -x "$PYTHON" ]]; then
    if [[ -n "${VINOPOP_PYTHON:-}" ]]; then
        echo "[install] VINOPOP_PYTHON=$VINOPOP_PYTHON is not an executable"
        exit 1
    fi
    missing+=("python3")
fi
has xdg-open || missing+=("xdg-utils")
case "$backend" in
    x11)
        # The XWayland backend (GNOME, sway, Hyprland ...): the whole process
        # runs on XWayland, so selection and clipboard go through xclip and
        # the compositor's X selection bridge (not wl-clipboard: mutter has
        # no data-control protocol). Keystrokes and typing use the X
        # server's XTEST through python-xlib, so no xdotool.
        has xclip || missing+=("xclip")
        if [[ -z "${WAYLAND_DISPLAY:-}" ]]; then
            notes+=("this is a plain Xorg session: vinoPop runs on it best-effort; GNOME, sway and other Wayland desktops (through XWayland) and KDE Plasma Wayland are the supported targets")
        fi
        ;;
    wayland_kde)
        { has wl-copy && has wl-paste; } || missing+=("wl-clipboard")
        ;;
    *)
        echo "[install] no desktop session found, so checking for either clipboard tool"
        if ! has xclip && ! has wl-copy; then
            clipboard_either=true
        fi
        ;;
esac
if [[ ${#missing[@]} -gt 0 ]]; then
    echo "[install] missing: ${missing[*]}"
    pkgs=()
    for m in "${missing[@]}"; do pkgs+=("$(pkg "$m")"); done
    echo "[install]   $(hint "${pkgs[@]}")"
fi
if $clipboard_either; then
    echo "[install] missing a clipboard tool: xclip (GNOME, sway and other desktops through XWayland, or Xorg) or wl-clipboard (KDE Plasma Wayland)"
    echo "[install]   $(hint xclip) (or wl-clipboard)"
fi
if [[ ${#missing[@]} -gt 0 ]] || $clipboard_either; then
    exit 1
fi

# The launchers run on the host. Checked from inside a toolbox or distrobox,
# the packages below are the container's, not what autostart will see.
if [[ -e /run/.containerenv || -e /run/.toolboxenv ]]; then
    notes+=("this shell is inside a toolbox or distrobox, so the checks above saw the container's packages, but autostart and the launcher run vinoPop on the host: run install.sh from a host terminal unless you know the host has them too")
fi
"$PYTHON" -c "import sys; sys.exit(sys.version_info < (3, 11))" 2>/dev/null \
    || { echo "[install] $PYTHON is older than Python 3.11, which vinoPop needs"
         exit 1; }
"$PYTHON" -c "import PySide6" 2>/dev/null \
    || notes+=("PySide6 is not installed, so there will be no tray icon: $(hint "$(pkg pyside6)") (not packaged on Ubuntu 24.04 and older: pip install PySide6 into a venv)")
# The KDE backend reaches KWin (cursor position, active window) and
# KGlobalAccel (the hotkey) through dbus-python, and carries on without it.
if [[ "$backend" == "wayland_kde" ]] && ! "$PYTHON" -c "import dbus" 2>/dev/null; then
    notes+=("dbus-python is not installed, so on KDE Plasma Wayland the hotkey, popup placement and active-window lookup won't work: $(hint "$(pkg dbus)")")
fi
if ! "$PYTHON" -c "import Xlib" 2>/dev/null; then
    if [[ "$backend" == "wayland_kde" ]]; then
        notes+=("python-xlib is not installed (optional on KDE Plasma Wayland)")
    else
        echo "[install] missing python-xlib: $(hint "$(pkg xlib)"), or pip install python-xlib into the venv"
        exit 1
    fi
fi
# The VinoUI frontend draws every window: a release ships it prebuilt in bin/,
# a checkout builds it.
build_gui() {
    cargo build --release --locked --manifest-path "$REPO_DIR/gui/Cargo.toml"
}
# The upgrader of 1.8.4 and older unpacks a release without its prebuilt
# frontend, so fetch that here, checked like get.sh checks it (pinned by
# `test_get_sh.py::test_an_upgrader_that_skips_the_frontend_still_gets_it`).
fetch_gui() (
    set -e
    version="$(cat "$REPO_DIR/VERSION")"
    base="${VINOPOP_RELEASE_BASE:-https://github.com/karanshukla/vinoPop/releases/download/$version}"
    asset="vinopop-gui-$(uname -m)-linux"
    work="$(mktemp -d)"
    trap 'rm -rf "$work"' EXIT
    cd "$work"
    for name in SHA256SUMS "$asset"; do
        curl -fsSL --retry 5 --retry-delay 2 --retry-all-errors --connect-timeout 20 \
            -o "$name" "$base/$name" || exit 1
    done
    awk -v f="$asset" '$2 == f || $2 == "*" f { print $1 "  " f }' SHA256SUMS > want
    [[ "$(wc -l < want)" -eq 1 ]] || exit 1
    sha256sum -c --strict --quiet want || exit 1
    install -Dm755 "$asset" "$REPO_DIR/bin/vinopop-gui"
)
if [[ ! -x "$REPO_DIR/bin/vinopop-gui" && -f "$REPO_DIR/VERSION" ]]; then
    echo "[install] downloading the VinoUI frontend (vinopop-gui)..."
    fetch_gui || echo "[install] could not download vinopop-gui for $(uname -m)"
fi
if [[ -x "$REPO_DIR/bin/vinopop-gui" ]]; then
    install -Dm755 "$REPO_DIR/bin/vinopop-gui" "$GUI_BIN_FILE"
elif [[ -f "$REPO_DIR/gui/Cargo.toml" ]] && has cargo; then
    echo "[install] building VinoUI frontend (vinopop-gui)..."
    # rust-lld, the default linker since Rust 1.90, has crashed linking build
    # scripts: one retry with the system linker.
    if ! build_gui; then
        echo "[install] build failed; retrying with the system linker"
        RUSTFLAGS="${RUSTFLAGS:-} -C linker-features=-lld" build_gui
    fi
    install -Dm755 "$REPO_DIR/gui/target/release/vinopop-gui" "$GUI_BIN_FILE"
elif [[ -x "$REPO_DIR/gui/target/release/vinopop-gui" ]]; then
    install -Dm755 "$REPO_DIR/gui/target/release/vinopop-gui" "$GUI_BIN_FILE"
else
    echo "[install] missing vinopop-gui, which draws vinoPop's windows: install Rust (https://rustup.rs) and run install.sh again to build it"
    exit 1
fi
for note in "${notes[@]}"; do
    echo "[install] note: $note"
done

# Launchers run the vinopop script, not main.py, so the process is named
# vinopop.
mkdir -p "$AUTOSTART_DIR" "$APPS_DIR" "$ICON_DIR" "$PLUGIN_DIR" "$(dirname "$BIN_FILE")"

# Clean up old launchers so we don't end up with duplicate entries in
# the menu (or two autostart entries) after upgrading.
rm -f "${LEGACY_FILES[@]}"

# The Exec= line, quoted per the Desktop Entry spec by the function the
# Settings toggle uses, so a checkout path with spaces, quotes, $, ` or % works.
EXEC_LINE="$(PYTHONPATH="$REPO_DIR" "$PYTHON" -c '
import sys
from core.autostart import _exec_quote
print(" ".join(_exec_quote(a) for a in sys.argv[1:]))' "$PYTHON" "$REPO_DIR/vinopop")"

cat > "$AUTOSTART_FILE" <<EOF
[Desktop Entry]
Type=Application
Name=vinoPop
Comment=PopClip-inspired floating action popup
Exec=${EXEC_LINE}
Icon=${APP_ID}
Terminal=false
Categories=Utility;
X-GNOME-Autostart-enabled=true
StartupNotify=false
EOF
# systemd-xdg-autostart-generator warns on an executable .desktop
chmod 644 "$AUTOSTART_FILE"

# Write the launcher .desktop using the app ID as its icon name. It opens
# Settings; the autostart entry above starts vinoPop quietly.
cat > "$APP_FILE" <<EOF
[Desktop Entry]
Type=Application
Name=vinoPop
GenericName=Text action popup
Comment=PopClip-inspired floating popup of context-aware actions on selected text
Exec=${EXEC_LINE} --settings
Icon=${APP_ID}
Terminal=false
Categories=Utility;TextTools;
Keywords=popup;text;clipboard;snippets;ai;productivity;popclip;
StartupNotify=false
StartupWMClass=vinopop
X-GNOME-UsesNotifications=true
EOF
chmod +x "$APP_FILE"
update-desktop-database "$APPS_DIR" 2>/dev/null || true
# KDE's launcher search and taskbar read their own cache, which doesn't see a
# new .desktop file until it's rebuilt.
if has kbuildsycoca6; then kbuildsycoca6 >/dev/null 2>&1 || true; fi

write_command

# Mirror the icon under the app ID so desktop environments can resolve it.
if [[ -f "$REPO_DIR/icons/vinopop.svg" ]]; then
    install -Dm644 "$REPO_DIR/icons/vinopop.svg" "$ICON_FILE"
fi
gtk-update-icon-cache -f "$ICON_DIR/../.." 2>/dev/null || true

# AppStream metadata, so GNOME Software / KDE Discover describe vinoPop
if [[ -f "$REPO_DIR/data/${APP_ID}.metainfo.xml" ]]; then
    install -Dm644 "$REPO_DIR/data/${APP_ID}.metainfo.xml" "$METAINFO_FILE"
fi

drop_release_install

echo "[install] autostart written to $AUTOSTART_FILE"
echo "[install] launcher entry written to $APP_FILE"
echo "[install] vinoPop will start automatically next login,"
echo "[install]   and shows up in Synapse / Mint menu / GNOME Activities."
echo "[install] launchers run: ${PYTHON}"
echo "[install] command written to $BIN_FILE"
case ":$PATH:" in
    *":$(dirname "$BIN_FILE"):"*) echo "[install] to start now: vinopop" ;;
    *) echo "[install] to start now: $BIN_FILE ($(dirname "$BIN_FILE") is not on your PATH)" ;;
esac
echo "[install] uninstall: bash $0 --uninstall (deletes the AI model; add --purge to delete settings and history too)"
