#!/usr/bin/env bash
# Install or upgrade vinoPop from a GitHub release, for this user:
#
#   curl -fsSL https://github.com/karanshukla/vinoPop/releases/latest/download/get.sh | bash
#
# Options go after `bash -s --`, e.g. `| bash -s -- --with-ai`; --help lists
# them.
#
# It downloads the release's SHA256SUMS and source tarball, refuses the tarball
# unless it's listed there and matches, and unpacks it into
# ~/.local/share/vinopop/<version>, behind the ~/.local/share/vinopop/app link
# the launchers use, so an upgrade only moves the link. Then it runs that
# release's install.sh, which checks the system packages and writes the
# launchers. No sudo; it says which system packages to install if any are
# missing. On an image-based distro (Fedora Atomic, openSUSE Aeon) the missing
# Python ones go in that same venv instead, so they need no layering. It keeps a checked copy of itself as vinopop-upgrade, which
# Settings' Check for updates runs with VINO_UPDATE_TAG set.
#
# From a git clone, bash install.sh instead.

# Everything is in main, called on the last line: piped into bash, a download
# cut short must not run half a script.
set -euo pipefail

REPO="karanshukla/vinoPop"
ROOT="${XDG_DATA_HOME:-$HOME/.local/share}/vinopop"
APP="$ROOT/app"
VENV="$ROOT/venv"
BIN="${XDG_BIN_HOME:-$HOME/.local/bin}"

say() { printf '== %s\n' "$*"; }
die() { printf '✗ %s\n' "$*" >&2; exit 1; }

# fetch NAME: download a release asset into $WORK and check it against
# SHA256SUMS, where it must be listed exactly once.
fetch() {
    curl -fsSL --retry 5 --retry-delay 2 --retry-all-errors --connect-timeout 20 \
        -o "$WORK/$1" "$BASE/$1" || die "download failed: $BASE/$1"
    (cd "$WORK" \
        && awk -v f="$1" '$2 == f || $2 == "*" f { print $1 "  " f }' SHA256SUMS > "want-$1" \
        && [ "$(wc -l < "want-$1")" -eq 1 ] \
        && sha256sum --check --strict --quiet "want-$1") \
        || die "$1 doesn't match the release's SHA256SUMS. Nothing was changed."
}

# A read-only /usr, where a system package needs layering and a reboot. Same
# checks as install.sh's image_kind().
image_based() {
    [ -e /run/ostree-booted ] ||
        findmnt -no OPTIONS -T /usr 2>/dev/null | tr , '\n' | grep -qx ro
}

# The distro's Python: PyGObject and dbus-python come from the system, not pip.
# /usr/bin/python3 first, since Homebrew's python3 can lead PATH.
system_python() {
    if [ -x /usr/bin/python3 ]; then echo /usr/bin/python3; else command -v python3; fi
}

# The pip names of the packages vinoPop needs that this system doesn't have.
missing_python_packages() {
    local py="$1"
    "$py" -c "import PySide6.QtWidgets, PySide6.QtSvg" 2>/dev/null || echo "PySide6-Essentials"
    "$py" -c "import Xlib" 2>/dev/null || echo "python-xlib>=0.33"
}

# Create $VENV, or start it over when the distro moved to another Python: its
# packages are under the old version's directory, where the new one won't look.
make_venv() {
    local py="$1" version
    version="$("$py" -c 'import sys; print("python%d.%d" % sys.version_info[:2])')"
    if [ ! -x "$VENV/bin/python" ] || [ ! -d "$VENV/lib/$version/site-packages" ]; then
        "$py" -m venv --clear --system-site-packages "$VENV"
    fi
}

# Not read from the header above: piped into bash, $0 is the shell.
usage() {
    cat <<'EOF'
Usage: vinopop-upgrade [OPTIONS]
       curl -fsSL https://github.com/karanshukla/vinoPop/releases/latest/download/get.sh | bash -s -- [OPTIONS]

Installs or upgrades vinoPop from a GitHub release, for this user.

  vN.N.N       that release instead of the newest
  --with-ai    also the offline AI (openvino, rapidocr, vinospeak) in a venv
               that sees the system's desktop bindings, several hundred MB.
               An upgrade keeps and updates it if it's there.
  --uninstall  the release's own install.sh --uninstall, then the files here
               and the AI model (--purge also deletes settings and history)
  -h, --help   print this and change nothing
EOF
}

main() {
    local tag="${VINO_UPDATE_TAG:-}" ai=0 uninstall=0 arg
    local passthrough=()
    for arg in "$@"; do
        case "$arg" in
            -h|--help) usage; return 0 ;;
        esac
    done
    for arg in "$@"; do
        case "$arg" in
            v[0-9]*) tag="$arg" ;;
            --with-ai) ai=1 ;;
            --uninstall) uninstall=1 ;;
            --purge|--yes) passthrough+=("$arg") ;;
            *) die "unknown option: $arg" ;;
        esac
    done
    if [ -n "$tag" ] && ! [[ "$tag" =~ ^v[0-9]+(\.[0-9]+)*$ ]]; then
        die "not a release tag: '$tag'"
    fi
    [ "$(id -u)" -ne 0 ] || die "run this as yourself, not root: vinoPop installs into your home"

    if [ "$uninstall" = 1 ]; then
        [ -x "$APP/install.sh" ] || [ -f "$APP/install.sh" ] || die "no release install in $APP"
        bash "$APP/install.sh" --uninstall "${passthrough[@]}"
        # Older releases' install.sh keeps the AI model, so do it here too
        rm -rf "$ROOT"/v[0-9]* "$APP" "$VENV" "$ROOT/models" \
            "${XDG_CACHE_HOME:-$HOME/.cache}/vinopop/ov-cache"
        rm -f "$BIN/vinopop-upgrade"
        echo "vinoPop's release files removed"
        return
    fi

    local tool
    for tool in curl tar sha256sum awk python3; do
        command -v "$tool" >/dev/null || die "missing $tool: install it, then run this again"
    done
    # An upgrade keeps the offline AI where it's installed. The venv alone
    # doesn't mean that: it can hold just the desktop packages.
    if compgen -G "$VENV/lib/python*/site-packages/openvino" >/dev/null; then ai=1; fi

    # Where the assets are: a mirror, or CI's file:// fake release.
    if [ -n "${VINOPOP_RELEASE_BASE:-}" ]; then
        BASE="$VINOPOP_RELEASE_BASE"
    elif [ -n "$tag" ]; then
        BASE="https://github.com/$REPO/releases/download/$tag"
    else
        BASE="https://github.com/$REPO/releases/latest/download"
    fi
    WORK="$(mktemp -d)"
    # shellcheck disable=SC2064 # expand now
    trap "rm -rf '$WORK'" EXIT

    say "Downloading ${tag:-the latest release} from $BASE"
    curl -fsSL --retry 5 --retry-delay 2 --retry-all-errors --connect-timeout 20 \
        -o "$WORK/SHA256SUMS" "$BASE/SHA256SUMS" || die "download failed: $BASE/SHA256SUMS"
    local tarball
    tarball="$(awk '{ sub(/^\*/, "", $2); print $2 }' "$WORK/SHA256SUMS" \
        | grep -E '^vinopop-v[0-9][0-9.]*\.tar\.gz$' | head -1 || true)"
    [ -n "$tarball" ] || die "the release's SHA256SUMS lists no vinopop tarball"
    fetch "$tarball"
    fetch get.sh
    # The VinoUI frontend, prebuilt for this machine when the release has one;
    # install.sh otherwise builds it with cargo, or says what's missing.
    local gui
    gui="vinopop-gui-$(uname -m)-linux"
    if awk '{ sub(/^\*/, "", $2); print $2 }' "$WORK/SHA256SUMS" | grep -qxF "$gui"; then
        fetch "$gui"
    else
        gui=""
    fi
    echo "checksums verified"

    local version="${tarball#vinopop-}"
    version="${version%.tar.gz}"
    local dest="$ROOT/$version"
    mkdir -p "$ROOT"
    rm -rf "$dest.new"
    mkdir "$dest.new"
    tar -xzf "$WORK/$tarball" -C "$dest.new" --strip-components=1 --no-same-owner
    [ "$(cat "$dest.new/VERSION" 2>/dev/null)" = "$version" ] || die "$tarball isn't the $version release"
    if [ -n "$gui" ]; then
        install -Dm755 "$WORK/$gui" "$dest.new/bin/vinopop-gui"
    fi
    rm -rf "$dest"
    mv "$dest.new" "$dest"

    local py packages=()
    py="$(system_python)" || die "python3 not found"
    if image_based && [ -z "${VINOPOP_PYTHON:-}" ]; then
        mapfile -t packages < <(missing_python_packages "$py")
    fi
    if [ "${#packages[@]}" -gt 0 ]; then
        say "Python packages this system's image doesn't have: ${packages[*]} (in $VENV)"
        # Not fatal: install.sh then names the packages to layer.
        if ! { make_venv "$py" && "$VENV/bin/python" -m pip --disable-pip-version-check install --quiet --upgrade "${packages[@]}"; }; then
            echo "could not install them with pip" >&2
        fi
    fi
    if [ "$ai" = 1 ]; then
        say "Offline AI packages (in $VENV)"
        make_venv "$py"
        "$VENV/bin/python" -m pip --disable-pip-version-check install --quiet --upgrade -r "$dest/requirements-ai.txt"
    fi

    # Before install.sh, so a failed dependency check still leaves the upgrade
    # to rerun once the packages are in.
    install -Dm755 "$WORK/get.sh" "$BIN/vinopop-upgrade"

    # The launchers run "$APP/vinopop", so the link is all an upgrade moves.
    local previous
    previous="$(readlink "$APP" 2>/dev/null || true)"
    ln -sfn "$version" "$APP.new"
    mv -Tf "$APP.new" "$APP"
    say "Writing the launchers"
    if [ -x "$VENV/bin/python" ]; then
        VINOPOP_PYTHON="$VENV/bin/python" bash "$APP/install.sh" </dev/null
    else
        bash "$APP/install.sh" </dev/null
    fi

    # A running vinoPop still has the previous release's files open until it
    # restarts, so that one stays; anything older goes.
    local old
    for old in "$ROOT"/v[0-9]*; do
        [ "$old" = "$dest" ] || [ "${old##*/}" = "$previous" ] || rm -rf "$old"
    done
    say "Installed vinoPop $version"
}

main "$@"
