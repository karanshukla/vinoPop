import os
import sys
import tempfile
from pathlib import Path

# Keep settings.json and caches out of the real home; xdg_paths reads these at import
_TMP = tempfile.mkdtemp(prefix="vinopop-tests-")
for var in ("XDG_CONFIG_HOME", "XDG_CACHE_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME"):
    os.environ[var] = os.path.join(_TMP, var.lower())

# Plugins import core modules by bare name, as they do once installed
ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "plugins_repo"))
sys.path.insert(0, str(ROOT))

import pytest  # noqa: E402

from plugin_system import compat  # noqa: E402

compat.install()


@pytest.fixture(autouse=True)
def _stop_leaked_clipboard_watchers():
    yield
    for name in ("clipboard_history", "vinopop_user_clipboard_history"):
        mod = sys.modules.get(name)
        if mod is not None and hasattr(mod, "shutdown"):
            try:
                mod.shutdown()
            except Exception:
                pass
