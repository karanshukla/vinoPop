"""Which OpenVINO device each model runs on.

The `ai_device` setting is "auto" (default), "NPU", "GPU" or "CPU". In
auto mode the LLM prefers the NPU, since OpenVINO GenAI handles the NPU's
static-shape requirement itself and the NPU is the efficient choice for a
model that sits idle between clicks. OCR prefers the CPU: PP-OCR
detection and recognition take a different input shape for every capture,
which the NPU can't compile for without padding every image to a fixed
size, and which the GPU recompiles for. Measured on a Core Ultra: CPU
0.12-0.53 s per capture, GPU 0.3-1.06 s for each new size (0.08 s only
for a size it has seen). The GPU plugin has also segfaulted in that
compile, taking vinoPop down with it.
"""

from __future__ import annotations

import functools
import logging

from . import telemetry

log = logging.getLogger("vinopop")

# A picked device falls back only to the ones after it here.
FALLBACK_CHAIN = ("NPU", "GPU", "CPU")
LLM_ORDER = FALLBACK_CHAIN
OCR_ORDER = ("CPU", "GPU")


@functools.lru_cache(maxsize=1)
def available_devices() -> tuple[str, ...]:
    telemetry.prepare()
    import openvino as ov

    devs = tuple(ov.Core().available_devices)
    log.info("[vino_ai] OpenVINO devices: %s", ", ".join(devs) or "none")
    return devs


@functools.lru_cache(maxsize=1)
def _log_npu_notes() -> None:
    """Pass ovfetch's view of the NPU to the log once. Diagnosis only: the
    NPU is still tried, and a failed compile falls back to GPU/CPU."""
    telemetry.prepare()
    import openvino as ov

    from . import ovfetch

    for warning in ovfetch.warnings(ov.__version__):
        log.warning("[vino_ai] %s (see `vinopop doctor`)", warning)


@functools.lru_cache(maxsize=1)
def _log_npu_missing() -> None:
    """Once per process: why OpenVINO didn't list an NPU the PCI bus has.
    Nothing on a machine without one."""
    from . import npu_preflight

    for line in npu_preflight.npu_missing_help():
        log.warning("[vino_ai] NPU not enumerated: %s", line)


def _setting() -> str:
    try:
        from core.settings import get_settings

        return str(get_settings().get("ai_device") or "auto").upper()
    except Exception:
        return "AUTO"


def forced() -> str | None:
    """The device the user picked by hand, or None in auto mode. A forced
    device is always tried, even one that failed before."""
    choice = _setting()
    return None if choice == "AUTO" else choice


def _listed(device: str) -> bool:
    # "GPU.0"/"GPU.1" on multi-GPU boxes: match on the family prefix.
    return any(x.split(".")[0] == device for x in available_devices())


def candidates(order: tuple[str, ...]) -> list[str]:
    """Devices to try, best first: `order` in auto mode. A picked device is
    tried first, then only the ones after it in FALLBACK_CHAIN, whether or
    not OpenVINO lists the pick. A pick that isn't in `order` leaves the
    auto order (pinned by
    `tests/test_vino_ai.py::test_a_picked_device_falls_back_only_to_the_ones_after_it`,
    `tests/test_vino_ai.py::test_an_absent_pick_continues_from_the_ones_after_it`,
    `tests/test_vino_ai.py::test_a_pick_outside_a_features_order_keeps_that_order`)."""
    present = [d for d in order if _listed(d)]
    if "NPU" in present:
        _log_npu_notes()
    elif "NPU" in order:
        _log_npu_missing()
    choice = _setting()
    if choice in order:
        after_pick = FALLBACK_CHAIN[FALLBACK_CHAIN.index(choice) :]
        present = [d for d in after_pick if d in present]
    return present or ["CPU"]


def fallback_note(
    what: str, order: tuple[str, ...], used: str, errors: list[str] | None = None
) -> str | None:
    """A sentence naming the picked device, the one `what` runs on and why,
    or None when the pick is in use or doesn't apply to `order`. `errors`
    are "DEVICE: reason" strings from the load."""
    picked = forced()
    if picked is None or picked not in order or picked == used:
        return None
    prefix = f"{picked}: "
    reason = next((e[len(prefix) :] for e in errors or () if e.startswith(prefix)), None)
    if reason is None:
        reason = "it failed earlier" if _listed(picked) else "OpenVINO doesn't list it"
    return f"{picked} was picked, but {what} runs on {used}: {reason}"
