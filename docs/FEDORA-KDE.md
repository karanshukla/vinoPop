# vinoPop on Fedora KDE Plasma (Wayland)

vinoPop auto-detects KDE Plasma Wayland (`XDG_SESSION_TYPE=wayland` and `KDE` in `XDG_CURRENT_DESKTOP`) and uses its native Wayland/KDE backend. Override with `VINOPOP_BACKEND=x11` or `VINOPOP_BACKEND=wayland_kde`.

| Feature | Implementation |
|---|---|
| Selection / clipboard | `wl-clipboard` (`wl-paste` / `wl-copy`) |
| Auto-popup on selection | `wl-paste --primary --watch` |
| Popup placement | `gtk4-layer-shell` (XWayland fallback if missing) |
| Global cursor position | KWin scripting (`workspace.cursorPos` over D-Bus) |
| Key / paste injection | RemoteDesktop portal, with `ydotool` + `ydotoold` fallback |
| Modifier + double-click | `/dev/input` |
| Global hotkey | KGlobalAccel over D-Bus |
| Tray icon | PySide6 `QSystemTrayIcon` (StatusNotifierItem) |

## Install dependencies

```sh
sudo dnf install -y \
    python3 python3-gobject python3-dbus \
    gtk4 libadwaita gtk4-layer-shell \
    wl-clipboard xdg-desktop-portal-kde python3-pyside6
# optional: Paste/Cut without the Remote Control prompt
sudo dnf install -y ydotool
# optional: offline AI and screen OCR (from checkout)
pip install --user -r requirements-ai.txt
```

`python3-pyside6` is only needed for the tray icon. OCR capture uses Spectacle (preinstalled on Fedora KDE).

### Paste, Cut, Select all, Backspace

On KDE Wayland, key injection uses the **Remote Control** portal (`org.freedesktop.portal.RemoteDesktop`):

- On first use, KDE prompts: *"vinoPop wants to control your keyboard"*. Enable **Allow restoring on future sessions** (Plasma 6.6.6+) and approve it. The restore token is saved to `~/.local/state/vinopop/remote-desktop.token`; delete that file to reset.
- While active, Plasma shows a *Remote Control* tray icon. vinoPop closes the session when idle so the icon disappears, and reopens it on the next Paste.
- If you decline the prompt, actions fall back to `ydotool` or copy to the clipboard with a notification.
- The portal sends key symbols mapped via your active layout (works on AZERTY, Dvorak, etc.).

**Fallback: `ydotool`:**

```sh
sudo dnf install -y ydotool
sudo usermod -aG input "$USER"   # log out and back in
rpm -ql ydotool | grep '\.service$'
```

Enable the `ydotoold` systemd unit (`systemctl --user enable --now ydotoold`). vinoPop checks `$YDOTOOL_SOCKET`, `$XDG_RUNTIME_DIR/.ydotool_socket`, and `/tmp/.ydotool_socket`. Because `ydotool` sends physical keycodes, it maps through your first configured KDE keyboard layout. (`wtype` does not work on KWin.)

Check `vinopop --doctor` (`key injection`) to verify the active method.

### Modifier + double-click

Enable in Settings and add your user to the `input` group:

```sh
sudo usermod -aG input "$USER"   # log out and back in
```

This monitors `/dev/input` devices, including hotplugged Bluetooth devices and `keyd` virtual keyboards. Check `input devices` in `vinopop --doctor` to verify access.

## Run

```sh
git clone https://github.com/karanshukla/vinoPop.git ~/vinopop
cd ~/vinopop
./vinopop
```

Logs: `~/.cache/vinopop/vinopop.log`.

## Known limitations

- **Global hotkey:** Verify bindings under **System Settings → Shortcuts**. If a shortcut fails, please file an issue with your keyboard layout.
- **Dismissal:** Because the popup never takes keyboard focus, `Esc` does not dismiss it on Wayland; it auto-hides on timeout or pointer leave.

Report bugs at [GitHub Issues](https://github.com/karanshukla/vinoPop/issues).
