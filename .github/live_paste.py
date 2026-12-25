#!/usr/bin/env python3
"""Release to paste through real key events and the real cursor context, old build against new:
live_paste.py name=binary [...]    Then the harness's clipboard fight, many times over."""
import collections, re, shutil, statistics, subprocess, sys, time
from pathlib import Path
root = Path(__file__).resolve().parent.parent
sys.path[:0] = [str(root / "testing" / p) for p in ("runners", "cloud_mock", "fixtures")]
import macos_runner as runner
from server import MockServer

class LiveTarget:
    pasteboard = ""
    def __init__(self, control):
        self.process = subprocess.Popen(["/tmp/livetarget"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        print("target:", self.process.stdout.readline().strip())
    def ask(self, line):
        self.process.stdin.write(line + "\n"); self.process.stdin.flush(); return self.process.stdout.readline().rstrip("\n")
    def close(self): self.process.stdin.close(); self.process.wait(5)

real_target, real_spawn = runner.Target, runner.spawn_yap
def live_spawn(command, env, **rest): return real_spawn(command, env={k: v for k, v in env.items() if k != "YAP_TEST_PASTEBOARD"}, **rest)

def quantiles(values):
    v = sorted(x for x in values if x == x) or [float("nan")]; return f"median {statistics.median(v):6.1f}  p95 {v[int(len(v) * .95)]:6.1f}  max {v[-1]:6.1f} ms"

builds = [a.split("=", 1) for a in sys.argv[1:]]
with MockServer() as server:
    for name, binary in builds:
        runner.Target, runner.spawn_yap = LiveTarget, live_spawn
        work = runner.work_dir(); runner.prepare_data(work, {**runner.app_config(), "smartContextFormatting": True})
        yap = runner.Yap(runner.staged(Path(binary)), work, runner.Cloud(server.base_url))
        try:
            yap.send("close_window"); time.sleep(1); times, modes, wrong = [], collections.Counter(), []
            for i in range(31):
                yap.target.ask("reset"); time.sleep(0.05); yap.drain(); yap.target.ask("down"); yap.wait("record_start"); time.sleep(0.1); yap.target.ask("up"); done = yap.outcome()
                text = yap.target.ask("get"); modes[(done.get("pasted"), done.get("smart_context"), done.get("paste_mode"))] += 1
                if text != "said that and then deploy it.": wrong.append(text)
                times.append(done.get("release_to_paste_ms") or float("nan")); time.sleep(0.05)
            print(yap.log.read_text()[-300:] if name != "traced" else ""); print(f"{name:7} live: first {times[0]:.1f} ms, then {quantiles(times[1:])}  {dict(modes)}  wrong texts: {len(wrong)} {wrong[:2]}")
            steps = collections.defaultdict(list)
            for line in yap.log.read_text().splitlines():
                if line.startswith("STEPS "):
                    last = 0.0
                    for part in line[6:].split():
                        key, at = part.split("="); steps[key].append((float(at) - last)); last = float(at)
            if steps: print(f"{name:7} steps:", ", ".join(f"{k} {statistics.median(v):.1f}" for k, v in steps.items()))
        finally: yap.close(); shutil.rmtree(work, ignore_errors=True)
        runner.Target, runner.spawn_yap = real_target, real_spawn
    # A new instance every time, as in the harness: another process takes the clipboard before the paste.
    for name, binary in builds:
        seen, noticed = collections.Counter(), []
        for i in range(20):
            work = runner.work_dir(); runner.prepare_data(work, runner.app_config())
            yap = runner.Yap(runner.staged(Path(binary)), work, runner.Cloud(server.base_url))
            try:
                yap.target.set_clipboard("before"); yap.target.contend("before_paste"); yap.record("context_continuation.wav"); yap.outcome()
                pastes = yap.target.pastes; seen["WRONG TEXT" if "copied by another app" in pastes else "nothing pasted" if not pastes else "own text pasted"] += 1
                if yap.target.clipboard()["text"] != "copied by another app": seen["NEWER COPY LOST"] += 1
                noticed += [float(m) for m in re.findall(r"NOTICED ([\d.]+)", yap.log.read_text())]
            finally: yap.close(); shutil.rmtree(work, ignore_errors=True)
        print(f"{name:7} contention, first paste of an instance: {dict(seen)}" + (f"  taken after {quantiles(noticed)}" if noticed else ""))
