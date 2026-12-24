#!/usr/bin/env python3
"""Generates Yap's test recordings: synthetic, so they contain nobody's voice.

Everything after the sine table is integer arithmetic, so each platform writes the same bytes, which
`manifest.json` pins. The speech-like clips have voiced pulses, moving formants, syllables and
pauses, enough to pass Yap's own voice check. They say nothing a real recognizer could transcribe;
`cloud_mock` recognizes each clip and answers with the transcript from `scenarios.json`.

    generate_fixtures.py             write any missing or outdated clip
    generate_fixtures.py --verify    check the clips on disk; exit 1 if one is missing or wrong
    generate_fixtures.py --pin       write all clips and update manifest.json
"""
from __future__ import annotations

import argparse
import array
import hashlib
import io
import json
import math
import os
import sys
import wave
from pathlib import Path

RATE = 16_000
HERE = Path(__file__).resolve().parent
AUDIO_DIR = HERE / "audio"
MANIFEST = HERE / "manifest.json"
COMMITTED_LIMIT = 500_000

# name: (milliseconds, seed, committed). `None` as the seed means silence. `bench_10s.wav` alone is
# 320 KB, which would take the total past 500 KB, so it is generated when needed instead.
CLIPS = {
    "meeting_correction.wav": (2_500, 11, True),
    "negation_and_flags.wav": (2_500, 23, True),
    "context_continuation.wav": (2_000, 37, True),
    "silence.wav": (1_500, None, True),
    "bench_10s.wav": (10_000, 53, False),
}

SINE_BITS = 12
SINE = [round(32_767 * math.sin(2 * math.pi * i / (1 << SINE_BITS))) for i in range(1 << SINE_BITS)]
# First three formants, in Hz, of a, e, i, o, u and schwa.
VOWELS = [
    (730, 1090, 2440),
    (530, 1840, 2480),
    (270, 2290, 3010),
    (570, 840, 2410),
    (300, 870, 2240),
    (500, 1500, 2500),
]


class Random:
    """A small fixed generator, because `random` doesn't promise the same values in every version."""

    def __init__(self, seed: int) -> None:
        self.state = seed

    def below(self, limit: int) -> int:
        self.state = (self.state * 1_103_515_245 + 12_345) & 0x7FFF_FFFF
        return (self.state >> 8) % limit


def speech_like(count: int, seed: int) -> array.array:
    random = Random(seed)
    samples = array.array("h", bytes(count * 2))
    at = RATE * (60 + random.below(60)) // 1000
    while at < count:
        # One syllable, then a short gap or now and then a pause between phrases.
        length = RATE * (110 + random.below(150)) // 1000
        pitch = 95 + random.below(60)
        formants = VOWELS[random.below(len(VOWELS))]
        loudness = 60 + random.below(41)
        attack, release = RATE // 50, RATE // 20
        harmonics = []
        for k in range(1, 3_600 // pitch):
            gain = sum(
                weight * 10_000 // (10_000 + (k * pitch - formant) ** 2)
                for formant, weight in zip(formants, (1_000, 600, 250))
            )
            if gain > 4:
                harmonics.append((k, gain))
        total = sum(gain for _, gain in harmonics)
        phase = 0
        for i in range(min(length, count - at)):
            # Pitch falls slightly through the syllable. Phase counts 1/2^20ths of a cycle.
            phase += (pitch * 1_024 - i * 4 * 1_024 // RATE * 8) * 1_024 // RATE
            value = sum(
                gain * SINE[(k * phase >> (20 - SINE_BITS)) & (len(SINE) - 1)]
                for k, gain in harmonics
            )
            envelope = min(1_024, i * 1_024 // attack, (length - i) * 1_024 // release)
            breath = random.below(121) - 60
            sample = value // total * envelope // 1_024 * loudness // 100 + breath
            samples[at + i] = max(-32_768, min(32_767, sample))
        gap = 30 + random.below(70) if random.below(5) else 180 + random.below(140)
        at += length + RATE * gap // 1000
    return samples


def render(name: str) -> bytes:
    milliseconds, seed, _ = CLIPS[name]
    count = RATE * milliseconds // 1000
    samples = array.array("h", bytes(count * 2)) if seed is None else speech_like(count, seed)
    if sys.byteorder == "big":
        samples.byteswap()
    out = io.BytesIO()
    with wave.open(out, "wb") as wav:
        wav.setnchannels(1)
        wav.setsampwidth(2)
        wav.setframerate(RATE)
        wav.writeframes(samples.tobytes())
    return out.getvalue()


def load_manifest() -> dict:
    return json.loads(MANIFEST.read_text(encoding="utf-8"))["clips"] if MANIFEST.exists() else {}


def problem_with(name: str, expected: dict) -> str | None:
    """Why the clip on disk is unusable, or `None`."""
    path = AUDIO_DIR / name
    if not path.exists():
        return "missing"
    data = path.read_bytes()
    try:
        with wave.open(io.BytesIO(data)) as wav:
            found = (wav.getframerate(), wav.getnchannels(), wav.getsampwidth(), wav.getnframes())
    except (wave.Error, EOFError) as error:
        return f"not a PCM WAV: {error}"
    if found != (RATE, 1, 2, RATE * CLIPS[name][0] // 1000):
        return f"wrong format: rate, channels, bytes per sample, frames = {found}"
    if hashlib.sha256(data).hexdigest() != expected.get("sha256"):
        return "contents differ from manifest.json"
    return None


def ensure() -> list[str]:
    """Writes missing or outdated clips and returns their names."""
    manifest = load_manifest()
    written = []
    AUDIO_DIR.mkdir(parents=True, exist_ok=True)
    for name in CLIPS:
        if problem_with(name, manifest.get(name, {})) is None:
            continue
        data = render(name)
        if hashlib.sha256(data).hexdigest() != manifest.get(name, {}).get("sha256"):
            raise RuntimeError(f"{name} doesn't match manifest.json; run with --pin if you changed it")
        # Renamed into place, as two suites may do this at once.
        partial = AUDIO_DIR / f"{name}.{os.getpid()}.part"
        partial.write_bytes(data)
        partial.replace(AUDIO_DIR / name)
        written.append(name)
    return written


def pin() -> None:
    clips = {}
    AUDIO_DIR.mkdir(parents=True, exist_ok=True)
    for name, (milliseconds, _, committed) in CLIPS.items():
        data = render(name)
        (AUDIO_DIR / name).write_bytes(data)
        clips[name] = {
            "sha256": hashlib.sha256(data).hexdigest(),
            "bytes": len(data),
            "duration_ms": milliseconds,
            "committed": committed,
        }
    MANIFEST.write_text(json.dumps({"clips": clips}, indent=2) + "\n", encoding="utf-8")


def verify() -> bool:
    manifest = load_manifest()
    ok = True
    committed = 0
    for name, (milliseconds, _, is_committed) in CLIPS.items():
        problem = problem_with(name, manifest.get(name, {}))
        if problem == "missing" and not is_committed:
            matches = hashlib.sha256(render(name)).hexdigest() == manifest.get(name, {}).get("sha256")
            problem = None if matches else "regenerates differently from manifest.json"
            note = "generated on demand"
        else:
            note = "16 kHz mono s16le"
        ok = ok and problem is None
        if is_committed and (AUDIO_DIR / name).exists():
            committed += (AUDIO_DIR / name).stat().st_size
        print(f"{'FAIL' if problem else 'ok':4}  {name:26} {milliseconds / 1000:4.1f} s  {problem or note}")
    print(f"committed audio: {committed:,} of {COMMITTED_LIMIT:,} bytes")
    return ok and committed < COMMITTED_LIMIT


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    action = parser.add_mutually_exclusive_group()
    action.add_argument("--verify", action="store_true")
    action.add_argument("--pin", action="store_true")
    args = parser.parse_args()
    if args.pin:
        pin()
    elif not args.verify:
        print("wrote", ", ".join(ensure()) or "nothing; all clips are current")
        return 0
    return 0 if verify() else 1


if __name__ == "__main__":
    sys.exit(main())
