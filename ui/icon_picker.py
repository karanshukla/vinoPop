"""Icon picker metadata helpers (VinoUI renders the picker inside `vinopop-gui`)."""

from __future__ import annotations

CURATED_ICONS: tuple[tuple[str, str], ...] = (
    ("web-browser-symbolic", "Web / URL"),
    ("system-search-symbolic", "Search"),
    ("utilities-terminal-symbolic", "Terminal"),
    ("edit-copy-symbolic", "Copy"),
    ("vinopop-clipboard-symbolic", "Clipboard"),
    ("document-edit-symbolic", "Edit / Transform"),
    ("preferences-desktop-locale-symbolic", "Translate / Globe"),
    ("vinopop-vinospeak-symbolic", "Speak / Audio"),
    ("folder-symbolic", "Folder"),
    ("text-x-generic-symbolic", "Document"),
    ("image-x-generic-symbolic", "Image / QR"),
    ("accessories-calculator-symbolic", "Calculator / Code"),
    ("view-pin-symbolic", "Pin / Bookmark"),
    ("dialog-information-symbolic", "Notify / Info"),
    ("sparkles", "AI / Smart"),
    ("input-keyboard-symbolic", "Keyboard"),
    ("channel-secure-symbolic", "Lock / Security"),
    ("preferences-system-symbolic", "Settings"),
    ("media-playback-start-symbolic", "Run / Play"),
    ("filter", "Filter"),
)


def curated_icon_names() -> list[str]:
    return [name for name, _ in CURATED_ICONS]
