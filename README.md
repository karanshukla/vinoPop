<p align="center"><img src="icons/vinopop.svg" width="96" height="96" alt="vinoPop icon: a bar of three buttons on the dark vino tile"></p>

<h1 align="center">vinoPop</h1>

<p align="center">A Linux text-selection popup bar inspired by PopClip, with offline AI actions running locally on your Intel NPU.</p>

<p align="center">Based on <a href="https://github.com/GaimsDevSoftware/linuxpop">LinuxPop</a> by Robert Berge.</p>

<p align="center"><img src="docs/media/popup.svg" width="800" alt="Dragging over a paragraph in Kate pops a dark bar of buttons above it: copy, search, translate, summarize, rewrite, explain and +9. Clicking Summarize opens a bubble that streams a two-sentence summary from the local model, with Copy and Replace chips. Then selecting a sudo modprobe command pops a shorter bar whose highlighted button is Run in terminal."></p>

When you highlight text in any app, vinoPop opens a floating action bar above the selection. Depending on what you selected, you can copy, search, translate, summarize, rewrite, or explain it with a local model, run it in a terminal, encode it, or evaluate math.

- Detects links, shell commands, file paths, email addresses, and plain text to show matching actions.
- Runs Gemma 4 locally via OpenVINO on an Intel NPU (falling back to GPU or CPU) for summarize, rewrite, explain, and translate. Press `Shift+Super+O` for screen-region OCR, or install **Read aloud** from the Plugin Manager to use [vinoSpeak](https://github.com/karanshukla/vinoSpeak).
- Press `Super+Shift+V` for clipboard history, pinned entries, and snippets with placeholders like `{date}` and `{clipboard}`.
- Extend it with `.py` plugins or the built-in recipe builder (Base64, JSON, hashes, timestamps, colors, calculator, case conversion, QR codes, and more).
- Everything stays local unless you trigger an online action like web search or opening a link. No telemetry or background network requests.

vinoPop runs natively on KDE Plasma Wayland and via XWayland on GNOME, sway, Hyprland, and other Wayland desktops. Plain Xorg sessions (Cinnamon, XFCE, MATE) are supported on a best-effort basis.

## Requirements

- Python 3.11+ (Ubuntu 24.04, Fedora 40, Debian 13, or newer).
- Releases ship the VinoUI frontend prebuilt for x86_64. On other architectures, or from a git clone, `install.sh` builds it, which needs [Rust](https://rustup.rs).
- For offline AI: an Intel NPU (Core Ultra or newer) with the [Intel Linux NPU driver](https://github.com/intel/linux-npu-driver), or iGPU/CPU fallback.

## Install

Install the system packages for your distribution:

```sh
# Ubuntu / Linux Mint / Debian
sudo apt-get install -y python3 python3-gi xdg-utils python3-pyside6.qtwidgets

# Fedora
sudo dnf install -y python3 python3-gobject xdg-utils python3-pyside6

# Arch
sudo pacman -S python python-gobject xdg-utils pyside6

# openSUSE Tumbleweed
sudo zypper install python3 python3-gobject xdg-utils python3-pyside6
```

Install the extra packages for your desktop ([details](docs/install.md#packages-for-your-desktop)):

| Desktop | Install |
|---|---|
| GNOME, sway, Hyprland, other non-KDE Wayland desktops, and plain Xorg | `xclip python3-xlib` |
| KDE Plasma Wayland | `wl-clipboard` and `python3-dbus`, plus optional `ydotool` |

Then install the latest release (no `sudo` needed; add `-s -- --with-ai` after `bash` for offline AI and OCR):

```sh
curl -fsSL https://github.com/karanshukla/vinoPop/releases/latest/download/get.sh | bash
vinopop
```

`get.sh` verifies the release against `SHA256SUMS`, unpacks it to `~/.local/share/vinopop`, and runs `install.sh` to set up autostart, the desktop entry, `~/.local/bin/vinopop`, and the `vinopop-gui` frontend.

- The AI model downloads once when you opt in during onboarding or on your first AI action.
- Upgrade with `vinopop-upgrade` or **Check for updates** in Settings > Advanced.
- Uninstall with `vinopop-upgrade --uninstall` (removes the downloaded AI model too).

See [docs/install.md](docs/install.md) for git-clone installs, immutable distros, running without a tray icon, and what uninstall keeps.

## Usage

- Select text in any app to show the action bar.
- `Super+Shift+Y` opens or closes the bar at the pointer. On X11, navigate buttons with arrow keys or `Tab` and run with `Enter` or `Space`.
- `Super+Shift+V` opens clipboard history and snippets.
- `Shift+Super+O` captures a screen region for OCR. Drag a box or [use the keyboard](docs/install.md#ocr-from-the-keyboard).
- Hold a modifier and double-click a word to open the bar (disabled by default in Settings).
- Press `Esc`, click elsewhere, or wait briefly to dismiss. Use the tray icon to toggle auto-popup or open Settings and Plugins.

Outside KDE Plasma, bind your desktop's custom shortcuts to `vinopop --trigger popup` (or `ocr`, `clipboard`, `settings`). Built-in X11 hotkeys only fire when an X11 window is focused. See [per-desktop shortcut setup](docs/install.md#hotkeys-off-kde).

<p align="center"><img src="docs/media/clipboard.svg" width="800" alt="In a reply drafted in Kate, Super+Shift+V opens the vinoPop clipboard picker on its Recent tab: a GitHub link, a screenshot, a modprobe command and a pinned note. Tab switches to Snippets, typing sig filters to ;sig and ;sign-off, and Enter pastes Thanks, Karan and today's date where the caret was."></p>

## Settings and plugins

Right-click the tray icon for **Settings**, or edit `~/.config/vinopop/settings.json`. See [How it works](docs/how-it-works.md#settings) for all keys.

Open **Plugins…** from the tray menu to manage bundled plugins or build no-code actions under **Custom**. Prebuilt search recipes for Wikipedia, Maps, YouTube, Stack Overflow, MDN, GitHub, PyPI, and npm are included. Custom Python plugins go in `~/.config/vinopop/plugins/` with a `register` function; see [CONTRIBUTING.md](CONTRIBUTING.md#writing-a-plugin).

## Known limitations

- Plain Xorg is best-effort; report issues on Cinnamon, XFCE, or MATE in the [issue tracker](https://github.com/karanshukla/vinoPop/issues).
- Native Wayland currently targets KDE Plasma; GNOME, sway, and Hyprland use XWayland ([Backends](docs/how-it-works.md#backends)).
- If another app holds an active X11 input grab (like an open context menu), clicking outside the popup may not dismiss it right away.

## Documentation

- [Install notes](docs/install.md): per-desktop packages, git clone setup, immutable distros, and hotkeys outside KDE.
- [How it works](docs/how-it-works.md): backends, offline AI, internals, and all settings.
- [Fedora KDE notes](docs/FEDORA-KDE.md): KDE Plasma Wayland backend and key injection.
- [CONTRIBUTING.md](CONTRIBUTING.md) and [SECURITY.md](SECURITY.md).

## Credits

vinoPop started as a fork of [LinuxPop](https://github.com/GaimsDevSoftware/linuxpop) by Robert Berge, who built the popup bar, plugin system, recipe builder, clipboard history, screen OCR, and KDE Wayland backend. Since then, AI and OCR moved offline onto OpenVINO, online text-sending plugins were removed, and speech switched to vinoSpeak.

## License

MIT. See [LICENSE](LICENSE).
