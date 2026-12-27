# Security

## What vinoPop does with your text

Your selections, clipboard history, and snippets stay on your machine. vinoPop requires no account and collects no telemetry.

Network requests happen only for explicit online actions:
- Web search and URL-opening actions.
- Update checks: **Check for updates**, or once a day after you turn on **Remind me about updates** (off by default). It's one anonymous request to GitHub, and a build from source never makes the daily one.
- The one-time AI model download from Hugging Face (on first AI action, or at startup if opted in).

Only `http`, `https`, `ftp`, and `mailto` links are passed to your browser or mail client. Custom URI schemes (`steam:`, `vscode:`, etc.) are rejected, and `file://` links open the containing folder instead of executing the file.

OCR, summarize, rewrite, explain, and translate run locally on OpenVINO. Before importing OpenVINO, vinoPop blocks `openvino_telemetry` for its own process; your `~/intel/openvino_telemetry` file is left untouched.

## Clipboard history

Clipboard history is stored as plain JSON at `~/.cache/vinopop/clipboard/history.json`, with copied images in `images/`. Snippets and settings live in `~/.config/vinopop/`. Files use mode `0600` in `0700` directories so other local users cannot read them, though they are unencrypted.

vinoPop skips recording:
- Password-manager secrets advertising `x-kde-passwordManagerHint` (`secret`) or `application/x-nspasteboard-concealed-type`.
- Copies made while a window matching `blocklist_patterns` is focused (works on X11 and KDE Plasma).
- Entries exceeding the `clipboard_history_max_text_kb` or `clipboard_history_max_image_mb` limits.

Press `Delete` (or click the trash button) under **Recent** in the clipboard picker to delete an entry and its image file from disk immediately.

## Reporting a vulnerability

Report security issues privately via GitHub's **Security → Report a vulnerability** tab rather than a public issue.
