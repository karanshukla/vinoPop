# Contributing

Plugins are the main way to extend vinoPop. See [Writing a plugin](#writing-a-plugin).

## Useful reports

Include in a bug report:

- Distro and desktop (`echo $XDG_CURRENT_DESKTOP`)
- Output from `vinopop --debug` (or `./vinopop --debug`)
- Steps to reproduce

## Development setup

Build the frontend with `cargo build --release --manifest-path gui/Cargo.toml` (`ui/gui_bridge.py` finds `gui/target/release/vinopop-gui` first), then run `./vinopop`.

Tests and linters run without OpenVINO:

```bash
uv venv
uv pip install --group dev
```

Enable the git hooks (`scripts/lint.sh`, `scripts/check_commits.sh`):

```bash
git config core.hooksPath .githooks
```

## Before pushing

```bash
uv run poe check    # ruff, ruff format --check, mypy, pytest
```

`uv run poe fix` fixes formatting and lint issues, and `uv run poe security` runs Bandit.

If you changed `gui/`, also run the following. Its window tests render every window headless with egui_kittest.

```bash
cargo fmt --manifest-path gui/Cargo.toml -- --check
cargo clippy --manifest-path gui/Cargo.toml --locked --all-targets -- -D warnings
cargo test --manifest-path gui/Cargo.toml --locked
```

## Guidelines

- **Scope:** Keep each PR to one concern.
- **Hardware-free tests:** Add headless tests where possible, and note hardware or desktop-only checks in the PR.
- **Comments:** Prefer clear naming and tests over comments, and cite test-pinned rules as ``(pinned by `tests/test_x.py::test_name`)``. See [docs/comment-style.md](docs/comment-style.md), checked by `tests/test_doc_links.py`.
- **Commits:** Use Conventional Commits (`feat:`, `fix:`, `docs:`, etc.); `CHANGELOG.md` is written from `git cliff`.
- **Widgets:** Use VinoUI's widgets (`Row`, `widgets::switch`, `widgets::icon_button`), which carry accessible names, and give any custom icon-only control a label.
- **UI strings and docs:** Keep UI strings in English, and update `README.md` for new top-level features.

## LLM contributions

LLM contributions are welcome. Please follow these practices:

- **Keep changes small and specific.** One tightly scoped change per PR. Don't lump in multiple fixes unless they depend on each other.
- **Own all your code.** Be ready to explain it, take feedback and make changes.
- **Write simply.** PR descriptions and commit messages should be short and easy to understand. Technical details belong in self-documenting code.
- **Say when you're unsure.** Open a draft PR, and an issue that references it if you want to discuss the approach. Proofs of concept are welcome, but don't expect a quick merge.
- **Ask before introducing anything new.** New standards, architectures, languages and libraries need the maintainer's approval first. Open an issue to discuss them.
- **Refactor safely.** Smaller refactors are welcome if they make the code cleaner and better structured (SOLID principles). Add tests that cover the current behaviour first.
- **Always state your testing hardware and setup:** distro, desktop, X11 or Wayland, and CPU/NPU for the AI actions. If you couldn't test something, say so.

## Project layout

```
vinopop             launcher (autostart and ~/.local/bin)
main.py             daemon entry point
core/               classifier, actions, settings, XDG paths, version, autostart, distro detection
triggers/           hotkeys, selection and double-click watchers, editable-field detection
plugin_system/      Plugin dataclass, plugin and recipe loaders, compatibility shims
ui/                 Python side of the windows: drives vinopop-gui over JSON lines
gui/                vinopop-gui, the VinoUI (Rust/egui) frontend that draws every window
capture/            screen OCR and region selector
tray/               tray protocol and Qt tray process
platform_backend/   X11 and KDE Wayland backends
vino_ai/            offline AI on OpenVINO: models, worker, OCR, doctor
plugins_repo/       bundled plugins and recipes
data/               AppStream metainfo
icons/  docs/  scripts/  tests/
```

## Writing a plugin

A plugin is a Python file in `~/.config/vinopop/plugins/` defining `register(register_plugin)`. vinoPop loads it at startup and after installation via Plugin Manager.

### Minimal example

```python
"""Example plugin: shout the selected text into a notification."""

import actions
from classifier import ContentType
from plugin_base import Plugin


def _shout(text: str) -> None:
    actions.notify("SHOUT", text.upper(), "face-surprise")


def register(register_plugin) -> None:
    register_plugin(
        Plugin(
            name="shout",
            icon="face-surprise-symbolic",
            tooltip="SHOUT IT",
            handler=_shout,
            content_types=(ContentType.PLAIN_TEXT,),
            priority=50,
        )
    )
```

Save as `~/.config/vinopop/plugins/shout.py` and restart vinoPop.

### Plugin API

`Plugin` is a dataclass in `plugin_base`:

| Field | Type | Meaning |
|---|---|---|
| `name` | `str` | Unique identifier |
| `icon` | `str` | Theme icon name ([freedesktop spec](https://specifications.freedesktop.org/icon-naming-spec/icon-naming-spec-latest.html)) |
| `tooltip` | `str` | Hover text on the popup button |
| `handler` | `Callable[[str], None]` | Called with selected text on click |
| `content_types` | `Iterable[ContentType]` | `()` for all types, or specific values |
| `priority` | `int` | Lower numbers appear first (default `100`) |
| `predicate` | `Callable[[str], bool] \| None` | Optional filter; hides button when false |
| `requires_editable` | `bool` | Hide in read-only widgets (default `false`) |

`ContentType` values: `COMMAND`, `URL`, `EMAIL`, `PATH`, `PLAIN_TEXT` (`core/classifier.py`).

### Tips

- Handlers run on a worker thread, so blocking I/O and subprocess calls are safe. Schedule main-loop work via `ui.loop.idle_add`. Use `actions.notify(title, body, icon)` instead of `notify-send`.
- Copy text with `actions.copy_to_clipboard(text)` (`from actions import copy_to_clipboard`) so it works on both X11 and KDE Wayland.
- The frontend draws plugin icons as VinoUI stroke icons, mapped from icon names in `map_icon_name` (`gui/src/state.rs`): add a mapping for a new name, or it falls back to the sparkles icon. Bundled custom icons live in `icons/` as `vinopop-<concept>.svg` and `vinopop-<concept>-symbolic.svg` (drawn with SVG paths, not `<text>`).
- Do not add `sys.path.insert` calls; `plugin_system/compat.py` exposes `classifier`, `plugin_base`, `actions`, and `settings` directly.

### Submitting a plugin to the built-in catalogue

Open a PR adding:
1. `plugins_repo/your_plugin.py` with `# vinopop-plugin-version: 1` on line 1 (recipes use `"version": 1` in JSON).
2. An entry in `plugins_repo/manifest.json`:
   ```json
   {
     "file": "your_plugin.py",
     "version": 1,
     "title": "Human-readable title",
     "description": "One-sentence summary shown in the manager",
     "tags": ["category", "more-tags"]
   }
   ```

Increment the version in both the file and `manifest.json` on updates. If removing a bundled plugin, add it to `plugins_repo/retired.json`. Check external tools with `shutil.which(...)` and notify via `actions.notify`.

## Releasing

1. Summarize `git cliff --unreleased` under `## [Unreleased]` in `CHANGELOG.md`.
2. Rename `## [Unreleased]` to `## [X.Y.Z] - YYYY-MM-DD`, add a fresh `## [Unreleased]` above it, and update compare links.
3. Commit directly to `main` as `docs(changelog): vX.Y.Z`.
4. Tag and push:
   ```bash
   git push origin main && git tag vX.Y.Z && git push origin vX.Y.Z
   ```
   `.github/workflows/release.yml` publishes the release from the matching `CHANGELOG.md` section. `core/version.py` reads the packaged `VERSION` file.
