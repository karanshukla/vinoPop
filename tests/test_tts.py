"""Read aloud (#45): the cached vinoSpeak voice in vino_ai/tts.py and the
Speak plugin, with vino_speak faked. No OpenVINO, model or audio needed."""

from __future__ import annotations

import io
import sys
import threading
import types

import pytest

from vino_ai import tts

_uncached_unstubbed_player = tts.player.__wrapped__
_unstubbed_candidates = tts.devices.candidates
_unstubbed_forced = tts.devices.forced


class _Speech:
    def __init__(self, text):
        self.text = text
        self.stopped = False
        self.finished = False

    @property
    def done(self):
        return self.stopped or self.finished

    def stop(self):
        self.stopped = True

    def wait(self, timeout=None):
        return True


class _Synth:
    made: list[str] = []
    refuse: set[str] = set()

    def __init__(self, device):
        _Synth.made.append(device)
        if device in _Synth.refuse:
            raise RuntimeError(f"{device} can't compile")
        self.device = device
        self.spoken: list[_Speech] = []

    def stream(self, text):
        return text


@pytest.fixture(autouse=True)
def fake_vinospeak(monkeypatch):
    mod = types.ModuleType("vino_speak")
    mod.Synthesizer = _Synth
    mod.Speech = lambda audio, player: _Speech(audio)
    monkeypatch.setitem(sys.modules, "vino_speak", mod)
    monkeypatch.setattr(tts, "player", lambda: "/usr/bin/paplay")
    _Synth.made, _Synth.refuse = [], set()
    monkeypatch.setattr(tts.devices, "candidates", lambda order: list(order))
    monkeypatch.setattr(tts, "_idle_minutes", lambda: 5.0)
    monkeypatch.setattr(tts, "_schedule_unload", lambda: None)
    monkeypatch.setattr(tts, "_synth", None)
    monkeypatch.setattr(tts, "_loaded_for", None)
    monkeypatch.setattr(tts.devices, "forced", lambda: None)
    monkeypatch.setattr(tts, "_speech", None)
    yield


def test_loads_once_on_the_npu_and_reuses_it():
    tts.speak("Hello there.")
    tts.speak("Again.")
    assert _Synth.made == ["NPU"]
    assert tts.device() == "NPU"


def test_reloads_when_explicit_device_changes(monkeypatch):
    current = ["auto"]
    monkeypatch.setattr(tts.devices, "available_devices", lambda: ("CPU", "GPU", "NPU"))
    monkeypatch.setattr(tts.devices, "_setting", lambda: current[0].upper())
    monkeypatch.setattr(tts.devices, "_log_npu_notes", lambda: None)
    monkeypatch.setattr(tts.devices, "candidates", _unstubbed_candidates)
    monkeypatch.setattr(tts.devices, "forced", _unstubbed_forced)

    tts.speak("Hello there.")
    assert tts.device() == "NPU"
    assert _Synth.made == ["NPU"]

    current[0] = "CPU"
    tts.speak("Again.")
    assert tts.device() == "CPU"
    assert _Synth.made == ["NPU", "CPU"]

    current[0] = "auto"
    tts.speak("Back to auto.")
    assert _Synth.made == ["NPU", "CPU", "NPU"]


def test_a_forced_device_that_fell_back_is_not_reloaded_every_read(monkeypatch):
    monkeypatch.setattr(tts.devices, "forced", lambda: "NPU")
    _Synth.refuse = {"NPU"}
    tts.speak("Hello there.")
    tts.speak("Again.")
    assert _Synth.made.count("GPU") == 1
    assert tts.device() == "GPU"


def test_a_new_read_cuts_off_the_one_still_playing():
    first = tts.speak("Hello there.")
    second = tts.speak("Again.")
    assert first.stopped and not second.stopped


def test_falls_back_when_the_npu_fails_to_compile():
    _Synth.refuse = {"NPU"}
    tts.speak("Hello.")
    assert _Synth.made == ["NPU", "GPU"]
    assert tts.device() == "GPU"


def test_no_device_compiles():
    _Synth.refuse = {"NPU", "GPU", "CPU"}
    with pytest.raises(RuntimeError, match="CPU can't compile"):
        tts.speak("Hello.")
    assert not tts.loaded()


def test_text_is_tidied_and_capped():
    speech = tts.speak("  one\n\ntwo\t three " + "x" * (tts.MAX_CHARS * 2))
    assert speech.text.startswith("one two three x")
    assert len(speech.text) == tts.MAX_CHARS
    with pytest.raises(ValueError):
        tts.speak(" \n ")


def test_stop_says_whether_anything_was_playing():
    assert not tts.stop()
    speech = tts.speak("Hello.")
    assert tts.speaking()
    assert tts.stop() and speech.stopped
    assert not tts.speaking() and not tts.stop()
    finished = tts.speak("Hello.")
    finished.finished = True
    assert not tts.stop()


@pytest.fixture
def long_passage(monkeypatch):
    """A passage that has played past the 5 min idle timeout, on a clock in
    whole seconds (`now[0]`) so the boundary is exact."""
    now = [1000.0]
    monkeypatch.setattr(tts.time, "monotonic", lambda: now[0])
    speech = tts.speak("A long passage.")
    now[0] += 301
    return speech, now


def test_idle_unload_waits_for_the_speech_to_end(long_passage):
    assert not tts.unload_if_idle()
    assert tts.loaded()


def test_the_idle_clock_starts_when_the_speech_ends(long_passage):
    speech, now = long_passage
    speech.finished = True
    assert not tts.unload_if_idle()
    assert tts._last_used == now[0]


def test_idle_unload_one_timeout_after_the_speech_ended(long_passage):
    speech, now = long_passage
    speech.finished = True
    tts.unload_if_idle()
    now[0] += 299
    assert not tts.unload_if_idle()
    now[0] += 1
    assert tts.unload_if_idle()
    assert not tts.loaded()


def test_the_idle_timer_rearms_while_still_talking(monkeypatch, long_passage):
    rearmed = []
    monkeypatch.setattr(tts, "_schedule_unload", lambda: rearmed.append(1))
    tts._unload_or_wait()
    assert rearmed == [1]


def test_the_idle_timer_does_not_rearm_once_unloaded(monkeypatch, long_passage):
    speech, now = long_passage
    speech.finished = True
    tts.unload_if_idle()
    now[0] += 300
    rearmed = []
    monkeypatch.setattr(tts, "_schedule_unload", lambda: rearmed.append(1))
    tts._unload_or_wait()
    assert rearmed == [] and not tts.loaded()


def test_idle_unload_off(monkeypatch):
    tts.speak("Hello.").finished = True
    monkeypatch.setattr(tts, "_last_used", 0.0)
    monkeypatch.setattr(tts, "_idle_minutes", lambda: 0.0)
    assert not tts.unload_if_idle()


def test_an_old_pw_play_is_skipped(monkeypatch):
    playback = types.ModuleType("vino_speak.playback")
    playback.PLAYERS = ("pw-play", "paplay", "aplay")
    monkeypatch.setitem(sys.modules, "vino_speak.playback", playback)
    monkeypatch.setattr(tts.shutil, "which", lambda name: f"/usr/bin/{name}")
    pick = _uncached_unstubbed_player
    helps = {"new": "  --raw  raw mode\n", "old": "  --format  Sample format\n"}
    for version, expected in (("new", "/usr/bin/pw-play"), ("old", "/usr/bin/paplay")):
        monkeypatch.setattr(
            tts.subprocess,
            "run",
            lambda *_a, v=version, **_k: types.SimpleNamespace(stdout=helps[v], stderr=""),
        )
        assert pick() == expected, version


def test_unavailable_without_vinospeak(monkeypatch):
    monkeypatch.setattr(tts.importlib.util, "find_spec", lambda _name: None)
    ok, reason = tts.available()
    assert not ok and "requirements-ai.txt" in reason


@pytest.fixture
def plugin(monkeypatch):
    import speak

    notes: list[tuple[str, str]] = []
    monkeypatch.setattr(
        speak.actions, "notify", lambda title, body, *_a, **_k: notes.append((title, body))
    )
    monkeypatch.setattr(speak, "_esc_watch", lambda _stop: lambda: None)
    monkeypatch.setattr(speak, "_stop_notification", lambda _stop: lambda: None)
    monkeypatch.setattr(speak, "_media_controls", lambda _stop: lambda: None)
    monkeypatch.setattr(tts, "available", lambda: (True, ""))
    return speak, notes


def test_plugin_registers_read_aloud(plugin):
    speak, _ = plugin
    registered = []
    speak.register(registered.append)
    assert [(p.name, p.icon, p.tooltip) for p in registered] == [
        ("speak", "vinopop-vinospeak-symbolic", "Read aloud")
    ]


def test_plugin_reads_and_says_it_is_loading(plugin):
    speak, notes = plugin
    speak._read("Hello there.")
    assert tts._speech.text == "Hello there."
    assert notes == [("Read aloud", "Loading the voice…")]


def test_plugin_says_nothing_once_the_voice_is_loaded(plugin):
    speak, notes = plugin
    speak._read("Hello there.")
    tts._speech.finished = True
    notes.clear()
    speak._read("Hello again.")
    assert notes == []


def test_a_second_click_stops_it(plugin, monkeypatch):
    speak, _ = plugin
    playing = tts.speak("Hello there.")
    speak._read("Something else.")
    assert playing.stopped
    assert tts._speech is None


def test_plugin_explains_a_missing_install(plugin, monkeypatch):
    speak, notes = plugin
    monkeypatch.setattr(tts, "available", lambda: (False, "vinoSpeak isn't installed"))
    speak._read("Hello.")
    assert notes == [("Read aloud", "vinoSpeak isn't installed")]
    assert not tts.loaded()


def test_plugin_reports_a_failed_load(plugin):
    speak, notes = plugin
    _Synth.refuse = {"NPU", "GPU", "CPU"}
    speak._read("Hello.")
    assert notes[-1][1].startswith("Couldn't read it aloud")


def test_a_click_while_the_voice_loads_is_dropped(plugin):
    speak, _ = plugin
    speak._busy.acquire()
    try:
        speak._read("Hello.")
    finally:
        speak._busy.release()
    assert not tts.loaded()


class _NotifySend:
    """notify-send -p -w: the id, then "stop" if Stop was clicked."""

    def __init__(self, lines):
        self.argv = None
        self.stdout = io.StringIO("".join(lines))
        self.killed = False

    def __call__(self, argv, **_kwargs):
        self.argv = argv
        return self

    def wait(self, timeout=None):
        return 0

    def kill(self):
        self.killed = True


def _offer(monkeypatch, lines):
    import speak

    fake = _NotifySend(lines)
    closed, stops = [], []
    monkeypatch.setattr(speak.subprocess, "Popen", fake)
    monkeypatch.setattr(speak, "_close_notification", closed.append)
    end = speak._stop_notification(lambda: stops.append(True))
    return fake, end, closed, stops


def test_stop_on_the_notification_stops_the_voice(monkeypatch):
    fake, end, closed, stops = _offer(monkeypatch, ["7\n", "stop\n"])
    for thread in threading.enumerate():
        if thread.name == "speak-stop-offer":
            thread.join(timeout=2)
    assert stops == [True]
    assert "stop=Stop" in fake.argv
    end()
    assert closed == [7]


def test_the_notification_goes_when_the_voice_finishes(monkeypatch):
    _fake, end, closed, stops = _offer(monkeypatch, ["7\n"])
    end()
    assert (closed, stops) == ([7], [])


def test_no_notify_send_means_no_notification(monkeypatch):
    import speak

    def _missing(*_a, **_k):
        raise FileNotFoundError("notify-send")

    monkeypatch.setattr(speak.subprocess, "Popen", _missing)
    speak._stop_notification(lambda: None)()
