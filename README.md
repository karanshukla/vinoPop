<p align="center"><img src="icons/vinopop.svg" width="96" height="96" alt="vinoPop logo"></p>

<h1 align="center">vinoPop</h1>

<p align="center">Select text, get a bar of things to do with it. The AI runs on your Intel NPU.</p>

<p align="center"><img src="docs/media/popup.svg" width="800" alt="Dragging over a paragraph in Kate pops a dark bar of buttons above it. Clicking Summarize opens a bubble with a two-sentence summary from the local model. Then selecting a sudo modprobe command pops a shorter bar with Run in terminal."></p>

Highlight text in any app and vinoPop puts a small bar above it: copy, search, translate, summarise, rewrite, explain. Select a command and it offers to run it. Select a sum and it does the maths. Think PopClip, but for Linux and offline.

Based on [LinuxPop](https://github.com/GaimsDevSoftware/linuxpop) by Robert Berge.

## What it does

- Picks its buttons to suit the selection: links, commands, file paths, email addresses or plain text.
- Summarises, rewrites, explains and translates with Gemma 4 on your own machine.
- Reads text out of any part of the screen (OCR).
- Keeps a clipboard history, with pinned entries and snippets.
- Takes plugins. Write one in Python, or build an action without code.
- Stays offline unless you click something that goes online, like a web search. No telemetry.

## Install

First the system packages:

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

Then the ones for your desktop ([details](docs/install.md#packages-for-your-desktop)):

| Desktop | Install |
|---|---|
| KDE Plasma Wayland | `wl-clipboard` and `python3-dbus`, plus optional `ydotool` |
| Everything else | `xclip python3-xlib` |

Then vinoPop, no `sudo` needed:

```sh
curl -fsSL https://github.com/karanshukla/vinoPop/releases/latest/download/get.sh | bash
vinopop
```

For offline AI and OCR, add `-s -- --with-ai` after `bash`. The model downloads once, when you first agree to it.

For the terminal commands without the bar or the tray, add `-s -- --no-gui` instead. That includes the AI and only needs Python, plus `python3-venv` on Debian and Ubuntu.

| To | Run |
|---|---|
| Upgrade | `vinopop-upgrade`, or **Check for updates** in Settings |
| Add or drop the bar and tray later | `vinopop-upgrade --gui` or `vinopop-upgrade --no-gui` |
| Uninstall | `vinopop-upgrade --uninstall` (removes the AI model too) |

[Install notes](docs/install.md) cover git clones, immutable distros and running without a tray icon.

## Requirements

- Python 3.11 or newer.
- For AI: an Intel NPU (Core Ultra or newer) with the [Intel NPU driver](https://github.com/intel/linux-npu-driver). Without one it uses the GPU or CPU.
- `x86_64` for the prebuilt window. On anything else, or from a git clone, `install.sh` builds it with [Rust](https://rustup.rs).

## Usage

| Keys | What happens |
|---|---|
| Select text | The bar appears |
| `Super+Shift+Y` | Opens or closes the bar at the pointer |
| `Super+Shift+V` | Clipboard history and snippets |
| `Shift+Super+O` | Reads text from a part of the screen you drag over |
| `Esc` | Closes the bar |

On GNOME, Sway, Hyprland and COSMIC, these keys only work while an X11 window has focus. Bind your desktop's own shortcuts to `vinopop --trigger popup` (or `ocr`, `clipboard`, `settings`) instead ([how](docs/install.md#hotkeys-off-kde)).

<p align="center"><img src="docs/media/clipboard.svg" width="800" alt="Super+Shift+V opens the clipboard picker over a reply in Kate. Ctrl+Tab switches to Snippets, typing sig filters them, and Enter pastes a sign-off with today's date."></p>

The AI works from a terminal too:

```sh
vinopop summarize < notes.txt
git diff | vinopop explain
vinopop rewrite "me and him goes to the shop"
vinopop translate --to German "Good morning"
vinopop ocr screenshot.png
vinopop describe photo.jpg
```

Settings and plugins are in the tray menu. Python plugins go in `~/.config/vinopop/plugins/` ([writing one](CONTRIBUTING.md#writing-a-plugin)). Install **Read aloud** from there to hear a selection through [vinoSpeak](https://github.com/karanshukla/vinoSpeak).

## Limits

- **Native Wayland is KDE Plasma only.** GNOME, Sway and Hyprland go through XWayland ([why](docs/how-it-works.md#backends)).
- **Plain Xorg is best-effort.** If something breaks on Cinnamon, XFCE or MATE, [tell me](https://github.com/karanshukla/vinoPop/issues).
- **Clicking away may not close the bar** while another app has a menu open.

## Docs

[Install notes](docs/install.md) · [How it works and all settings](docs/how-it-works.md) · [Fedora KDE notes](docs/FEDORA-KDE.md) · [Contributing](CONTRIBUTING.md) · [Security](SECURITY.md) · [Changelog](CHANGELOG.md)

## Credits

vinoPop started as a fork of [LinuxPop](https://github.com/GaimsDevSoftware/linuxpop) by Robert Berge, who built the popup bar, plugin system, recipe builder, clipboard history, screen OCR, and KDE Wayland backend. Since then, AI and OCR moved offline onto OpenVINO, online text-sending plugins were removed, and speech switched to vinoSpeak.

## License

[MIT](LICENSE). Part of [vinoPilot](https://vinopilot.ca): Copilot+ PC features for Linux, running locally on an Intel NPU.
