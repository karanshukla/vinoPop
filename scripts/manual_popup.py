#!/usr/bin/env python3
"""Manual test harness for the VinoUI floating selection popup."""

from __future__ import annotations

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))

from core.classifier import classify
from plugin_system import plugin_loader
from ui import loop
from ui.popup import PopupWindow


def main() -> int:
    text = " ".join(sys.argv[1:]) or "https://vinopilot.ca"
    plugin_loader.load_all()
    loop.init()
    popup = PopupWindow()
    ctype = classify(text)
    popup.show_for(text, 400, 300, ctype, editable=True)
    loop.timeout_add(8000, lambda: (popup.shutdown(), loop.quit(), False)[-1])
    loop.run()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
