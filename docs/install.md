# Install notes

See the [README](../README.md#install) for standard release installation. This page covers desktop packages, git-clone installs, immutable distros, and shortcuts outside KDE.

## Packages for your desktop

Package names differ on a couple of distros:
- `python3-xlib` is `python-xlib` on Arch and `python3-python-xlib` on openSUSE.

| Desktop | Install | Notes |
|---|---|---|
| GNOME, sway, Hyprland, other non-KDE Wayland, and plain Xorg | `xclip python3-xlib` | Runs under XWayland (or Xorg on best-effort basis). Uses `xclip` and Xlib/XTEST (`xdotool` is not needed). |
| KDE Plasma Wayland | `wl-clipboard`, `python3-dbus`, optional `ydotool` | Native Wayland via `wl-clipboard`. `python3-dbus` reaches KWin and KGlobalAccel for the hotkey and popup placement; `ydotool` avoids KDE's Remote Control prompt. |

## From a git clone

```sh
git clone https://github.com/karanshukla/vinoPop.git ~/vinopop
cd ~/vinopop
bash install.sh
pip install --user -r requirements-ai.txt   # optional: offline AI and OCR
vinopop
```

`install.sh` checks dependencies, sets up autostart and the app launcher, and writes `~/.local/bin/vinopop`. The app launcher opens Settings (`vinopop --settings`), starting vinoPop if needed.

To uninstall, run `bash ~/vinopop/install.sh --uninstall`. This removes launchers, the AI model, and its compile cache, and lists remaining user data (settings, clipboard history). Add `--purge` to delete user data too.

Release installs with `get.sh --with-ai` place AI packages in the same kind of virtual environment, made with `--system-site-packages` so the distro's PyGObject and PySide6 remain visible. For a git clone, create `.venv` the same way: `install.sh` runs the launchers with it, and without `--system-site-packages` there is no tray icon or KDE hotkey. Manage or delete downloaded models under **Settings → Advanced → Offline AI**.

## Immutable distros

The one-line install puts the Python packages your image doesn't have (PySide6, python-xlib) in `~/.local/share/vinopop/venv`, about 260 MB. Run it on the host, not inside a toolbox, since autostart runs on the host.

| Desktop | What to layer |
|---|---|
| KDE Plasma (Kinoite, Bazzite, Aurora) | Nothing |
| GNOME, Sway, COSMIC (Silverblue, Bluefin, Bazzite GNOME) | `xclip`: `rpm-ostree install xclip`, reboot, then run the install again. `brew install xclip` also works, with no reboot. |

After your distro moves to a new Python (a Fedora version upgrade usually does), run `vinopop-upgrade` once to set those packages up again.

- **From a git clone on Fedora Atomic:** `install.sh` prints the `rpm-ostree install` command if anything is missing. Reboot, then re-run it. For offline AI, create a venv with `python3 -m venv --system-site-packages .venv` and install `requirements-ai.txt` inside it; `install.sh` picks up `.venv` automatically.
- **openSUSE Aeon and Kalpa:** Untested with the one-line install. Layer core packages in one transaction (plus your desktop's packages from above), reboot, and run `install.sh`:
  ```sh
  sudo transactional-update pkg install python3-gobject python3-pyside6
  ```
- **NixOS and SteamOS:** Not officially supported; `install.sh` reports missing dependencies for you to provide.

## Hotkeys off KDE

On GNOME, sway, Hyprland, and COSMIC, built-in X11 hotkeys only fire while an X11 window is focused. Bind your desktop shortcuts to `vinopop --trigger popup` (or `ocr`, `clipboard`, `settings`) and clear the matching hotkey in vinoPop Settings.

| Desktop | Configuration |
|---|---|
| GNOME | Settings → Keyboard → Custom Shortcuts: `/home/you/.local/bin/vinopop --trigger popup` (full path, no `~`) |
| sway | `bindsym $mod+Shift+y exec ~/.local/bin/vinopop --trigger popup` |
| Hyprland | `bind = SUPER SHIFT, Y, exec, ~/.local/bin/vinopop --trigger popup` |
| COSMIC | Settings → Keyboard → Custom shortcuts (full path, like GNOME) |

## OCR from the keyboard

After pressing `Shift+Super+O`:
- Arrow keys: place and move the box
- `Shift` + arrow keys: resize the box
- `Enter`: run OCR on the box (or full screen if none)
- `Escape`: cancel

## Additional notes

- Pass `--no-tray` to run without PySide6/tray icon; run `python3 -m ui.settings_gui` or `python3 -m ui.plugin_manager` from a checkout to open those windows directly.
- Install `qrencode` for the QR code plugin.
- On Debian and Ubuntu, pass `--break-system-packages` to `pip --user` or use a `--system-site-packages` venv.
- Run `./vinopop` from a checkout without installing; `pkill -x vinopop` stops it.
- Run `vinopop --doctor` (or `--doctor --json`) to check AI packages, OpenVINO devices, and model integrity.
- Existing LinuxPop config, cache, and data directories are migrated to `vinopop` on first startup.
