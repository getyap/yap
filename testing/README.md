# Testing Yap

One set of scenarios, faults, benchmarks and soaks runs against the real app on macOS, Linux and Windows, and one gate decides whether the results are good enough to release. Everything here needs only Python 3.9 or later.

## Run it

Run on the platform you want to test, from the repository root. Use `python` instead of `python3` on Windows.

| Suite | Command | Proves |
|---|---|---|
| Replay | `python3 testing/replay/run_replay.py` | All 12 scenarios in `fixtures/scenarios.json` work |
| Faults | `python3 testing/faults/run_faults.py` | Yap recovers from outages, lost microphones, changed permissions, bad models and a busy clipboard |
| UI | `python3 testing/replay/run_ui.py` | The real windows work through AX, AT-SPI2 or UI Automation |
| Benchmark | `python3 testing/bench/run_bench.py` | Speed, memory, idle use and recording size |
| Soak, smoke | `python3 testing/soak/run_soak.py` | 120 dictations and 20 window cycles without a crash, leak or slowdown |
| Soak, extended | `python3 testing/soak/run_soak.py --profile extended --duration-secs 86400` | The same over 24 to 72 hours |
| Gate | `python3 testing/gate/evaluate_gate.py --results-dir build/test-results` | Everything above ran and passed |

Build the app first:

| Platform | Build |
|---|---|
| macOS | `scripts/build-app.sh` |
| Linux | `QMAKE=/usr/bin/qmake6 cargo build --release --manifest-path linux/Cargo.toml` |
| Windows | `cargo build --release --manifest-path windows/Cargo.toml`, then `dotnet publish` for `windows/YapUI` as in `windows-ci.yml` |

Each script starts its own mock server on a free port, runs `runners/<platform>_runner.py`, checks the report and writes it to `build/test-results/<platform>/<suite>.json`. It exits 1 if anything failed, was skipped or didn't run.

In a CI job that tests one platform, narrow the gate: `--require-platforms linux`. The release job collects all three folders and uses the default, which requires every platform and suite.

Test the test tools themselves:

```sh
python3 testing/fixtures/generate_fixtures.py --verify
python3 -m unittest discover -s testing/cloud_mock -p 'test_*.py'   # includes the real Rust speech client
python3 -m unittest discover -s testing/gate -p 'test_*.py'         # proves the gate catches regressions
```

## Compare with an older version

```sh
python3 testing/bench/run_bench.py --compare-ref main
```

This builds `main` in a temporary git worktree, measures it and then this checkout on the same machine, and writes a table next to the report. The worktree is removed afterwards. The gate prefers this comparison over the committed baseline, because it cancels out differences between machines.

Versions from before issue #31 have no test hooks. They ignore `YAP_SPEECH_ENDPOINT`, so a dictation would go to the real service. A runner must point such a build at the mock server some other way or report its dictation metrics as `null`. The gate then uses the committed baseline for whatever is `null`.

## What the modes mean

Every report and result has a `mode`:

| Mode | Meaning |
|---|---|
| `live_native` | The real app in a real desktop session, with a real or virtual audio device |
| `headless_ci_native` | The real app and real system APIs, with something substituted, such as Xvfb for the screen or a WAV file for the microphone |
| `simulated` | The app's logic without the app, such as key events fed straight to the shortcut engine |

Name what was substituted in `ui_mode` and `audio_mode`. Code that only compiled has no mode: it wasn't tested, so it can't be reported. The gate lists every simulated result as a warning, and fails a suite in which everything is simulated.

## Mock server

`cloud_mock/server.py` stands in for the speech service, model downloads and GitHub releases. Its docstring lists the environment variables and control endpoints. To use it by hand:

```sh
python3 testing/cloud_mock/server.py --port 8765 &
curl -d '{"mode": "http_503"}' http://127.0.0.1:8765/__control/configure
curl http://127.0.0.1:8765/__control/stats
```

It recognizes the clips in `fixtures/audio` and answers with their transcripts, so a wrong or truncated recording gives a wrong transcript. For `local_privacy_no_cloud_leak`, the runner arms a tripwire. The replay script then reads the count from the server rather than from the runner, and fails if the tripwire was never armed.

Downloads are 128 KB of filler, enough to test progress, stalls, cancelling and corrupt files. To download a model that works, pass `--models-dir` with the real files.

## Write a runner

`gate/report.py` documents the report format, and `python3 testing/gate/report.py <file>` checks a file. Both `--cloud-url` and `--control-url` are the server's base URL, without a path.

## Thresholds and baselines

`gate/thresholds.json` gives the reason for every limit. A metric fails if it is any of these:

- missing or `null`
- over its ceiling, which is sized for slow shared CI machines
- under its minimum, which means the measurement is wrong
- worse than the baseline by more than both the allowed percentage and the noise allowance

Whole-app and component metrics are separate, because a faster component doesn't make a faster app.

**The committed baselines are estimates for now**, marked `"status": "provisional"`. The gate warns about them. Replace each one by running this on the machine type that CI uses:

```sh
python3 testing/bench/run_bench.py --write-baseline
```

It only saves a run that passed. Soak baselines are edited by hand from the `metrics` in a soak report. Once all three are measured, add `--require-measured-baselines` to the release gate.

Update a baseline when a release makes something faster, so the gain is kept, or when a slowdown was accepted, with the reason in the pull request. Don't update one just to make a failing gate pass.

## What this can't cover

- **Long soaks:** GitHub-hosted jobs stop after 6 hours, so 24 to 72 hour soaks need a self-hosted runner. Checkpoints in `soak.json.checkpoint.json` survive a cancelled run, but the gate still fails it.
- **macOS permissions:** Accessibility and microphone access are granted per app by a person. Over SSH or on a hosted runner without that grant, AX automation and real pasting don't work. Use a logged-in Mac where the test app has been allowed.
- **Microphones:** CI has none. Injected WAV files skip the capture code, and a PipeWire virtual microphone skips only the hardware. Unplugging a real microphone still needs a person.
- **Recognition quality:** The clips are synthetic, so no real recognizer can transcribe them. `YAP_ASR_TEST_DIR` runs the on-device models on real speech in the `yap-core` tests.
- **The real service:** The mock checks that both clients follow the protocol as we know it. It can't notice Google changing it.
