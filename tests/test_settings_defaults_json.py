"""vinopop-gui embeds data/settings-defaults.json as its fallback for keys
settings.json doesn't hold, so it has to be DEFAULTS exactly.

Regenerate with:
    python -c "import json; from core.settings import DEFAULTS; \
open('data/settings-defaults.json','w').write(json.dumps(DEFAULTS, indent=2, sort_keys=True)+'\\n')"
"""

import json
from pathlib import Path

from core.settings import DEFAULTS

EXPORTED = Path(__file__).resolve().parent.parent / "data" / "settings-defaults.json"


def test_the_gui_defaults_match_core_settings():
    assert json.loads(EXPORTED.read_text(encoding="utf-8")) == json.loads(json.dumps(DEFAULTS))
