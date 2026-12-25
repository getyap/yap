#!/usr/bin/env python3
"""Live capture through Core Audio with a virtual microphone, old build against new: audio_probe.py name=binary [...]

Uses the real app: no injected WAV. BlackHole is both the default output and the default input, so what
afplay plays is what Yap hears.
"""
import array, json, math, shutil, statistics, struct, subprocess, sys, tempfile, time, wave
from pathlib import Path
root = Path(__file__).resolve().parent.parent
sys.path[:0] = [str(root / "testing" / p) for p in ("runners", "cloud_mock", "fixtures")]
import macos_runner as runner
from server import MockServer

def tone(path, seconds, hz=1000, rate=48000):
    with wave.open(str(path), "wb") as w:
        w.setnchannels(1); w.setsampwidth(2); w.setframerate(rate)
        w.writeframes(b"".join(struct.pack("<h", int(12000 * math.sin(2 * math.pi * hz * i / rate))) for i in range(int(seconds * rate))))

def pcm(path):
    out = Path(tempfile.mkdtemp()) / "a.wav"
    subprocess.run(["afconvert", "-f", "WAVE", "-d", "LEI16@16000", "-c", "1", str(path), str(out)], check=True)
    data = out.read_bytes(); at = data.index(b"data") + 8
    a = array.array("h"); a.frombytes(data[at:at + (len(data) - at) // 2 * 2]); return a

print(json.dumps(runner.host()))
ok = True
for build in sys.argv[1:]:
    name, binary = build.split("=", 1)
    with MockServer() as server:
        work = runner.work_dir(); runner.prepare_data(work, runner.app_config())
        yap = runner.Yap(runner.staged(Path(binary)), work, runner.Cloud(server.base_url))
        try:
            yap.send("set_wav", wav=None); yap.send("close_window"); time.sleep(1)
            opening, missing, first_level = [], [], []
            for i in range(24):
                yap.drain(); a = time.perf_counter(); yap.send("start_recording", mode="hold"); opened = (time.perf_counter() - a) * 1000
                started = yap.wait("record_start"); time.sleep((1.1 if name == "silent" else 0.55) + 0.037 * (i % 7)); yap.send("stop_recording")
                stopped = yap.wait("record_stop", "record_failed")
                if stopped["event"] == "record_failed": print("   failed:", stopped); ok = False; continue
                yap.wait("transcribe_failed", "paste_done", timeout=30); yap.send("event", name="dismiss"); time.sleep(0.25)
                if i: opening.append(opened); missing.append(stopped["mono_ms"] - started["mono_ms"] - stopped["samples"] / 16)
            print(f"{name:6} start command to recording: median {statistics.median(opening):6.1f} ms (min {min(opening):.1f}, max {max(opening):.1f})   "
                  f"audio missing at the end: median {statistics.median(missing):6.1f} ms, worst {max(missing):.1f}")
            # A steady tone, to see that nothing is dropped, repeated or played at the wrong speed.
            clip = work / "tone.wav"; tone(clip, 2.0)
            before = len(yap.history()); yap.drain(); yap.send("start_recording", mode="hold"); time.sleep(0.6 if name == "silent" else 0.2)
            print(f"{name:6} while recording (pid {yap.pid}):", subprocess.run(["/tmp/streams"], capture_output=True, text=True).stdout.strip())
            player = subprocess.Popen(["afplay", str(clip)]); player.wait(); yap.send("stop_recording")
            yap.wait("paste_done", "transcribe_failed", timeout=30); saved = pcm(yap.history_after(before + 1)[0]["audio"])
            loud = [i for i in range(0, len(saved) - 160, 160) if max(abs(v) for v in saved[i:i + 160]) > 3000]
            inside = saved[loud[0] + 1600:loud[-1] - 1600]; ups = [i - inside[i - 1] / (inside[i] - inside[i - 1]) for i in range(1, len(inside)) if inside[i - 1] < 0 <= inside[i]]
            periods = [b - a for a, b in zip(ups, ups[1:])]; hz = 16000 / statistics.fmean(periods); odd = sum(abs(p - 16) > 1.5 for p in periods)
            print(f"{name:6} tone: {(loud[-1] - loud[0]) / 16:.0f} ms heard of 2000, {hz:.2f} Hz, {odd} irregular periods of {len(periods)}"); ok = ok and abs(hz - 1000) < 5 and (odd == 0 or name == "old")
            for _ in range(5): time.sleep(1)
            print(f"{name:6} afterwards:", subprocess.run(["/tmp/streams"], capture_output=True, text=True).stdout.strip())
            u = runner.usage(yap.pid); print(f"{name:6} idle afterwards: footprint {u['footprint_mb']:.1f} MB, rss {u['rss_mb']:.1f} MB, threads {u['threads']}")
            print(yap.log.read_text()[-800:])
        finally: yap.close(); shutil.rmtree(work, ignore_errors=True)
sys.exit(0 if ok else 1)
