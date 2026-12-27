# How it works

Architecture notes, desktop backends, offline AI, and `settings.json` reference.

## Backends

vinoPop picks a backend from your session:

- **XWayland / X11** (GNOME, sway, Hyprland, other non-KDE Wayland desktops, and plain Xorg): Runs under XWayland (or Xorg). Selection and clipboard use `xclip` (GNOME's mutter lacks the data-control protocol, so `wl-clipboard` is avoided here); keystrokes, pointer position, and window queries use python-xlib and XTEST instead of `xdotool`.
- **KDE Plasma Wayland:** Uses `wl-clipboard`, and KWin scripting for pointer and active-window lookups. Floating windows (popup bar, AI bubble) run through XWayland so they can be placed at exact coordinates.

Override auto-detection with `VINOPOP_BACKEND=x11` or `VINOPOP_BACKEND=wayland_kde`.

On KDE Plasma Wayland:
- Global hotkeys register through KGlobalAccel (visible under **System Settings → Shortcuts**).
- Paste and Cut use the Remote Control portal, with `ydotool` + `ydotoold` as a fallback.
- Modifier + double-click requires membership in the `input` group.
- Enabling desktop accessibility (AT-SPI) anchors the popup to selected text when supported.

See [FEDORA-KDE.md](FEDORA-KDE.md) for KDE setup details.

## Offline AI

OCR, summarize, rewrite, explain, translate, and read aloud run locally via OpenVINO. The LLM and speech synthesis (vinoSpeak's Kokoro-82M under `~/.cache/vinospeak/`) prefer the Intel NPU and fall back to iGPU or CPU; OCR prefers the CPU.

Install AI dependencies into the Python environment running vinoPop (use `--break-system-packages` or a `--system-site-packages` venv on Debian/Ubuntu):

```sh
pip install --user -r requirements-ai.txt
```

The default model is **Gemma 4 E2B**; set `"ai_llm_model": "gemma-4-e4b"` in `settings.json` for Gemma 4 E4B. Set `"ai_device"` to `"NPU"`, `"GPU"`, or `"CPU"` to pick a device. It is tried first, then only the ones after it (NPU, GPU, CPU), so picking the CPU uses nothing else; OCR never uses the NPU, so picking it leaves OCR on its auto order. A fallback is logged with the reason. Before loading on the NPU, a short-lived subprocess probe checks for a wedged driver so the main process falls back cleanly to GPU and notifies you how to reload `intel_vpu`. If a device fills its whole token budget but almost none of it decodes to text (Gemma 4 on an NPU compiler older than OpenVINO 2026.3, [openvino#35222](https://github.com/openvinotoolkit/openvino/issues/35222)), vinoPop reruns the answer on the next device and skips the broken one until its driver, compiler, OpenVINO or model changes.

### Diagnostics (`doctor`)

`vinopop doctor` (or `doctor --json`; `--doctor` still works) reports installed AI packages, OpenVINO devices and fallback order, model digest integrity, [ovfetch](https://github.com/karanshukla/ovfetch) compatibility, NPU driver/compiler/device-node checks, OpenVINO telemetry block status, and key-injection support.

## Settings

Configured options are saved to `~/.config/vinopop/settings.json`. Only keys you change are written so updated defaults apply automatically.

`vinopop settings` reads and changes the same file from a terminal, and a running vinoPop picks the change up:

```sh
vinopop settings                       # list them all, marking what you changed
vinopop settings theme                 # print one
vinopop settings show_on_selection off # change one
vinopop settings theme --reset         # back to the default
```

Lists and objects are given as JSON. A value of the wrong type is refused, but text values such as `theme` aren't checked against the table below.

| Key | Default | Description |
|---|---|---|
| `hotkey` | `super+shift+y` | Shortcut to toggle the popup. |
| `hotkey_source` | `primary` | Text source for the hotkey: `primary` or `clipboard`. |
| `clipboard_hotkey` | `super+shift+v` | Opens clipboard history and snippets. Empty disables. |
| `ocr_hotkey` | `shift+super+o` | Captures a screen region for OCR. Empty disables. |
| `clipboard_history_enabled` | `true` | Save copied text and images to clipboard history. |
| `snippet_triggers_enabled` | `false` | Expand snippet triggers as you type. |
| `snippet_shell_enabled` | `false` | Allow `{shell:CMD}` in snippets. |
| `show_on_selection` | `true` | Automatically show the popup on text selection. |
| `auto_hide_initial_ms` | `6500` | Milliseconds before hiding if the pointer never enters. |
| `auto_hide_leave_ms` | `4000` | Milliseconds before hiding after the pointer leaves. |
| `min_selection_length_enabled` | `false` | Enable minimum selection length filter. |
| `min_selection_length` | `2` | Minimum characters required for auto-popup when enabled. |
| `terminal_keep_open` | `true` | Keep terminal open after a command finishes. |
| `terminal_confirm_run` | `true` | Confirm before running a command in a terminal. |
| `search_engine` | `google` | Search engine: `google`, `duckduckgo`, `bing`, `brave`, `startpage`, `ecosia`, `kagi`, `qwant`, `yandex`, or `custom`. |
| `search_engine_custom_url` | `""` | Custom search URL template with `{q}` when `search_engine` is `custom`. |
| `double_click_popup_enabled` | `false` | Open popup on modifier + double-click. |
| `double_click_modifier` | `ctrl` | Modifier for double-click (`ctrl`, `alt`, `super`, `shift`). |
| `translate_target_lang` | `en` | Target ISO language code for Translate. |
| `ai_device` | `auto` | Inference device: `auto`, `NPU`, `GPU`, or `CPU`. |
| `ai_llm_model` | `gemma-4-e2b` | Local LLM: `gemma-4-e2b` or `gemma-4-e4b`. |
| `ai_idle_unload_minutes` | `5` | Unload LLM and voice after idle minutes (`0` keeps loaded). |
| `editable_atspi_listener_enabled` | `false` | Use AT-SPI for editable detection and selection geometry. |
| `popup_anchor_to_selection` | `true` | Anchor popup to selection box (requires AT-SPI). |
| `theme` | `dark` | UI theme: `dark`, `light`, or `system`. |
| `system_title_bar` | `false` | Use the desktop's title bar and window buttons on vinoPop's windows. |
| `system_colors` | `false` | With `theme` set to `system`, use KDE's color scheme, or another desktop's accent color. |
| `popup_button_size` | `22` | Popup button size in pixels. |
| `max_popup_buttons` | `24` | Maximum buttons shown in the popup. |
| `popup_overflow_mode` | `expand` | Row overflow behavior: `expand`, `wrap`, or `cap`. |
| `popup_force_all_modifier` | `""` | Modifier (`alt`, `ctrl`, `shift`, `super`) held while selecting to show all matching plugins. |
| `selection_debounce_ms` | `150` | Delay in milliseconds after selection settles before showing popup. |
| `ignore_whitespace_only` | `true` | Ignore whitespace-only selections. |
| `blocklist_patterns` | `[]` | Case-insensitive window title or `WM_CLASS` substrings to suppress popup and history capture. |
| `readonly_app_classes` | `[]` | Extra `WM_CLASS` substrings treated as read-only. |
| `hotkey_use_polling` | `true` | Poll keyboard instead of `XGrabKey` to avoid WM grab conflicts. |
| `clipboard_history_size` | `25` | Number of history entries to keep. |
| `clipboard_history_images` | `true` | Save copied images in clipboard history. |
| `clipboard_history_max_text_kb` | `1024` | Max text size to store (KB). |
| `clipboard_history_max_image_mb` | `20` | Max image size to store (MB). |
| `clipboard_poll_interval` | `0.5` | Clipboard polling interval in seconds when XFixes is unavailable. |
| `snippet_variables` | `{}` | `{name: value}` map used by `{var:NAME}` in snippets. |
| `trigger_blocklist_patterns` | `[]` | Window blocklist applied to snippet trigger expansion. |
| `plugin_order` | `[]` | Plugin names ordered first in the popup. |
| `disabled_plugins` | `[]` | Individual plugin names disabled inside bundled files. |
| `ai_prefetch_model` | `false` | Download the AI model at startup instead of on first use. |
| `ai_prefetch_asked` | `false` | Records explicit user consent for model prefetching. |
| `ai_load_timeout_seconds` | `120` | Seconds before timing out a device load and falling back. |
| `ocr_describe_images` | `false` | Offer or run AI image descriptions on OCR captures. |
| `show_welcome_dialog` | `true` | Show the onboarding tour on first run. |
| `update_reminders` | `false` | Check GitHub for a new release once a day and show one notification for it. |
| `auto_update` | `false` | With `update_reminders` on, install the new release too, then restart when the popup is closed. Release installs only. |
| `icon_style` | `color` | Button icon style: `color` or `glyph`. |
| `popup_text_labels` | `false` | Show action names instead of icons in the popup. |
| `tray_icon_style` | `color` | Tray icon style: `color`, `light`, or `dark`. |
| `tray_idle_minutes` | `0` | Minutes before hiding the tray icon when idle (`0` disables). |

### Why the defaults are what they are

- **Privacy switches are opt-in:** `double_click_popup_enabled`, `snippet_triggers_enabled`, `snippet_shell_enabled`, `ai_prefetch_model`, `update_reminders`, and `auto_update` are off by default. `ai_prefetch_model` only triggers when `ai_prefetch_asked` is also `true`.
- **Hotkeys:** `clipboard_hotkey` uses `super+shift+v` to avoid clashing with Klipper. `hotkey_use_polling` avoids WM grab bugs (such as Cinnamon swallowing `Shift+Super` first presses). `popup_force_all_modifier` is empty by default so it doesn't collide with desktop drag shortcuts.
- **AT-SPI:** `editable_atspi_listener_enabled` is off by default and hidden from the Settings UI due to stability issues with `xapp-sn-watcher` on Cinnamon; modifier + double-click covers the main editable-field use case.

## The KDE Wayland backend

Implemented in `platform_backend/wayland_kde.py`:

- **Selection watching:** `wl-paste --primary --watch echo` notifies on selection changes; vinoPop debounces bursts and ignores the initial startup value, restarting `wl-paste` with backoff if the compositor restarts.
- **Pointer and active window:** Queried via a persistent `_kwin_query` helper process with short caching for concurrent callers.
- **Modifier + double-click:** Reads `/dev/input` via a shared evdev hub (covering native Wayland windows and `keyd`), resolving modifiers through `libxkbcommon`.
- **Popup surface:** An XWayland window (`ui/gui_bridge.py` starts it without `WAYLAND_DISPLAY`, the only way to make winit pick X11), since a Wayland toplevel can neither place itself at a given position nor hide.
- **URL opening and hotkeys:** Raises the browser via KWin script after `xdg-open` to avoid focus-stealing prevention. Global hotkeys use KGlobalAccel (`kde_hotkey.py`); OCR enforces one active capture at a time.

## Telling a command from prose

`core/classifier.py` votes per non-blank line as command, prose, or neutral (comments, `fi`/`done`, continuations, heredoc bodies, bare assignments). A selection classifies as a command when at least one line votes command and command lines are not outnumbered by prose. Ambiguous first words (`make`, `file`, `python`, `go`) and single pipes (`|`) require supporting command evidence in the same segment; unknown tools require `--flag`; shell operators (`&&`, `||`, `$(`, `${`, heredocs) match directly in shorter selections. All classifier regexes run in linear time.

## Recipe commands

`plugin_system/recipe_loader.py` passes placeholder values as positional arguments to `bash` and assigns them to variables in a prelude instead of interpolating into shell source. Arithmetic contexts (`$(( ))`, `(( ))`, `[[ -eq ]]`, `let`, `declare -i`, array subscripts) and quoted heredocs are rejected. Snippet placeholders (`{date}`, `{clipboard}`, `{ask:}`) expand one token at a time and never run on selected text. Chains pass each transform's output as `{text}` to the next step until a terminal action runs.

## Editable detection

`triggers/editable_detect.py` checks, in order:
1. Recent AT-SPI focus events (when `editable_atspi_listener_enabled` is enabled).
2. A bounded AT-SPI tree walk inside the active window.
3. Built-in read-only viewer classes plus `readonly_app_classes`.
4. Defaults to editable when unsure.

AT-SPI queries are skipped if another user owns a running `at-spi-bus-launcher`.

## Keystrokes and hotkeys on X11

Keystrokes use python-xlib and XTEST, releasing held modifiers before chords and binding missing keysyms to separate spare keycodes temporarily. Global hotkeys (`triggers/hotkey.py`) run in dedicated X connections, grab Caps/Num Lock variants, follow `MappingNotify` remaps, filter autorepeat timestamps, and support polling via `hotkey_use_polling`.

## The popup window

The popup is a warm `vinopop-gui popup --serve` process (`gui/src/popup_win.rs`) that `ui/popup.py` drives over JSON lines on stdin, sending each `show` with the buttons and a monitor-clamped position. The window is undecorated, always on top and opened without taking focus, and resizes itself to the buttons it draws. Arrow/`Tab`/`Enter`/`Space`/`Esc` navigation works while it has keyboard focus.

## Clipboard history and snippets

Implemented in `plugins_repo/clipboard_history.py` so Plugin Manager can install and update it as a single file.

### Snippet trigger timing

Expanding a typed trigger sequences small delays around releasing the boundary key, sending BackSpaces, pasting, moving the caret back to `{cursor}`, releasing modifiers, and restoring the previous clipboard so target apps (including Electron and terminals) do not drop keys or paste stale clipboard data. On Wayland, expansions stage to clipboard and `PRIMARY` and paste with `Shift+Insert` instead of `ydotool type` to preserve non-ASCII characters.

### Pasting from the clipboard picker

Because the picker takes focus, pasting releases modifiers, re-activates the target window, waits for focus to settle, and types short single-line entries over XTEST (falling back to `Ctrl+V` / `Ctrl+Shift+V` for longer or multi-line entries). The picker is `vinopop-gui clipboard` (`gui/src/clipboard_win.rs`).

## The Run in terminal dialog

`core/actions.py` runs `vinopop-gui confirm-run` (`gui/src/dialogs.rs`), which shows the command with **Cancel**, **Edit**, and **Run**. `Enter` runs a single-line command; a multi-line one needs **Run** or `Ctrl+Enter`. `Esc` cancels.

## Threads and X11

- **No `XInitThreads`:** Calling `XInitThreads` breaks hotkey grabs when python-xlib and PyGObject share a process. Instead, each X11 thread uses its own `Display` connection.
- **`SIGCHLD` left at default:** Setting `SIG_IGN` caused `subprocess.run()` UI freezes in Python 3.12 under frequent `xclip` calls.

## Demos

Run `python3 docs/media/demos.py` to regenerate `popup.svg` and `clipboard.svg`.
