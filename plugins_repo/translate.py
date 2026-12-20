# vinopop-plugin-version: 4
"""Translate the selection in place, offline, using the VinoUI AI Result Bubble."""

from __future__ import annotations

import logging
import threading

from plugin_base import Plugin

log = logging.getLogger("vinopop")

# (code, label in its own language, English name for the prompt)
_LANGS = [
    ("en", "English", "English"),
    ("no", "Norsk", "Norwegian"),
    ("sv", "Svenska", "Swedish"),
    ("da", "Dansk", "Danish"),
    ("de", "Deutsch", "German"),
    ("fr", "Français", "French"),
    ("es", "Español", "Spanish"),
    ("it", "Italiano", "Italian"),
    ("nl", "Nederlands", "Dutch"),
    ("pt", "Português", "Portuguese"),
    ("pl", "Polski", "Polish"),
    ("ru", "Русский", "Russian"),
    ("uk", "Українська", "Ukrainian"),
    ("fi", "Suomi", "Finnish"),
    ("cs", "Čeština", "Czech"),
    ("tr", "Türkçe", "Turkish"),
    ("ar", "العربية", "Arabic"),
    ("hi", "हिन्दी", "Hindi"),
    ("zh-CN", "中文", "Simplified Chinese"),
    ("ja", "日本語", "Japanese"),
    ("ko", "한국어", "Korean"),
]
_ENGLISH_NAME = {code: name for code, _label, name in _LANGS}


def _target_lang() -> str:
    try:
        from settings import get_settings

        code = get_settings().get("translate_target_lang") or "en"
    except Exception:
        code = "en"
    return code if code in _ENGLISH_NAME else "en"


def _save_target_lang(code: str) -> None:
    try:
        from settings import get_settings

        s = get_settings()
        s.set("translate_target_lang", code)
        s.save()
    except Exception:
        log.exception("[translate] couldn't save the target language")


def _translate(text: str) -> None:
    text = text.strip()
    if not text:
        return
    from ui import ai_bubble
    from vino_ai import ai_worker

    state = {"code": _target_lang()}

    def _run(sink) -> None:
        try:
            ai_worker.run_into(sink, "translate", text, lang=_ENGLISH_NAME[state["code"]])
        except Exception as exc:  # noqa: BLE001 - shown in bubble, logged in full
            log.exception("[translate] run failed")
            sink.push_done(error=f"Translation failed: {exc}")

    def _on_lang_change(code: str, bubble) -> None:
        if code not in _ENGLISH_NAME or code == state["code"]:
            return
        state["code"] = code
        _save_target_lang(code)
        new_sink = bubble.restart("Translating…")
        threading.Thread(target=_run, args=(new_sink,), daemon=True).start()

    languages = [(code, label) for code, label, _name in _LANGS]
    ai_bubble.show(
        "Translate to",
        _run,
        languages=languages,
        selected_lang=state["code"],
        on_lang_change=_on_lang_change,
    )


def register(register_plugin) -> None:
    register_plugin(
        Plugin(
            name="translate",
            icon="preferences-desktop-locale-symbolic",
            tooltip="Translate",
            handler=_translate,
            content_types=(),
            priority=45,
        )
    )
