"""Tests the mock server, both request by request and with Yap's real Rust client.

The Rust tests need cargo and are skipped without it.
"""
from __future__ import annotations

import base64
import http.client
import json
import os
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import unittest
import urllib.error
import urllib.request
import wave
from pathlib import Path
from urllib.parse import urlencode, urlsplit

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
sys.path[:0] = [str(HERE), str(HERE.parent / "fixtures")]

import generate_fixtures  # noqa: E402
import server as mock  # noqa: E402

MEETING = "Let's meet on Tuesday, sorry, Wednesday."
CONTEXT = "And then deploy it."
OPEN_CONNECTIONS: list = []
FORM = {"Content-Type": "application/x-www-form-urlencoded"}


def setUpModule() -> None:
    generate_fixtures.ensure()


def pcm_of(name: str) -> bytes:
    with wave.open(str(generate_fixtures.AUDIO_DIR / name)) as wav:
        return wav.readframes(wav.getnframes())


class Client:
    """The steps of GoogleSpeechSession, one at a time."""

    def __init__(self, base: str) -> None:
        self.address = urlsplit(base).netloc
        self.ofs = 0
        self.rid = 10_001

    def request(self, method: str, query: dict, body: str | None = None, headers: dict | None = None):
        connection = http.client.HTTPConnection(self.address, timeout=20)
        OPEN_CONNECTIONS.append(connection)
        connection.request(method, f"{mock.SPEECH_PATH}?{urlencode(query)}", body, headers or {})
        return connection.getresponse()

    def open(self, **changes: str):
        query = {"VER": "8", "RID": "10000", "CVER": "22", "X-HTTP-Session-Id": "gsessionid", "t": "1"}
        headers = {**FORM, "x-goog-api-key": "k", "x-webchannel-content-type": "application/x-protobuf"}
        response = self.request("POST", {**query, **changes}, "count=0", headers)
        if response.status == 200:
            self.gsessionid = response.headers["x-http-session-id"]
            length, body = response.read().split(b"\n", 1)
            assert len(body) == int(length)
            self.sid = json.loads(body)[0][1][1]
        return response

    def upload(self, *messages: bytes, ofs: int | None = None):
        form = {"count": str(len(messages)), "ofs": str(self.ofs if ofs is None else ofs)}
        form.update({f"req{i}___data__": base64.b64encode(m).decode() for i, m in enumerate(messages)})
        query = {"VER": "8", "gsessionid": self.gsessionid, "SID": self.sid, "RID": self.rid, "AID": "0"}
        self.rid += 1
        response = self.request("POST", query, urlencode(form), FORM)
        if response.status == 200:
            self.ofs += len(messages)
        response.read()
        return response

    def listen(self, aid: int = 0):
        return self.request("GET", {"VER": "8", "gsessionid": self.gsessionid, "SID": self.sid,
                                    "RID": "rpc", "AID": str(aid), "CI": "0", "TYPE": "xmlhttp"})

    def dictate(self, pcm: bytes) -> list:
        """Sends a clip and returns every [id, payload] of the reply."""
        self.open()
        self.upload(CONFIG)
        for at in range(0, len(pcm), 16_000):
            self.upload(audio(pcm[at : at + 16_000]))
        self.upload(mock.END_OF_AUDIO)
        return parse_frames(self.listen().read())


CONFIG = mock.proto(1, b"beyond-a2a-recognizer") + b"\x10\x00"


def audio(pcm: bytes) -> bytes:
    return mock.proto(mock.AUDIO_FIELD, mock.proto(1, pcm))


def parse_frames(data: bytes) -> list:
    entries = []
    while data:
        length, rest = data.split(b"\n", 1)
        entries += json.loads(rest[: int(length)])
        data = rest[int(length) :]
    return entries


def transcript_in(entries: list) -> str:
    """Reads the reply the way parse_reply does."""
    text = ""
    for _, (first, *_) in entries:
        if first in ("close", "noop"):
            continue
        message = mock.parse_proto(base64.b64decode(first))
        for number in (mock.REPLY_FIELD, 1, 3):
            message = mock.parse_proto(message.get(number, b"")) if number != 3 else message
        text += "".join(words(message.get(3, b"")))
    return text


def words(hypothesis: bytes) -> list[str]:
    # parse_proto keeps only the first of each field, so walk the repeated tokens here.
    found, at = [], 2
    while at < len(hypothesis):
        size = hypothesis[at + 1]
        token = hypothesis[at + 2 : at + 2 + size]
        found.append(token[2:].decode())
        at += 2 + size
    return found


class ServerTest(unittest.TestCase):
    def setUp(self) -> None:
        self.server = mock.MockServer()
        self.server.__enter__()
        self.addCleanup(self.server.__exit__)
        self.base = self.server.base_url

    def tearDown(self) -> None:
        while OPEN_CONNECTIONS:
            OPEN_CONNECTIONS.pop().close()

    def control(self, action: str, body: object = None) -> dict:
        data = None if action == "stats" else json.dumps(body or {}).encode()
        with urllib.request.urlopen(f"{self.base}/__control/{action}", data, 10) as response:
            return json.load(response)

    def get(self, path: str):
        return urllib.request.urlopen(self.base + path, timeout=10)


class Speech(ServerTest):
    def test_each_clip_gets_its_transcript(self) -> None:
        for name, text in json.loads((mock.FIXTURES / "scenarios.json").read_text("utf-8"))["fixtures"].items():
            with self.subTest(name):
                entries = Client(self.base).dictate(pcm_of(name))
                self.assertEqual([entry[0] for entry in entries], [1, 2, 3, 4])
                self.assertEqual(entries[-1][1], ["close"])
                self.assertEqual(transcript_in(entries), text)
                self.assertIn("(exact)", self.control("stats")["last_session"]["match"])
        self.assertEqual(self.control("stats")["protocol_errors"], [])

    def test_recognizes_a_clip_recorded_through_a_microphone(self) -> None:
        # Quieter, offset by an odd amount and padded, as a virtual microphone would deliver it.
        import array
        for name, text in (("meeting_correction.wav", MEETING), ("context_continuation.wav", CONTEXT)):
            samples = array.array("h", pcm_of(name))
            quiet = array.array("h", [sample * 2 // 3 for sample in samples]).tobytes()
            heard = Client(self.base).dictate(bytes(2 * 1_237) + quiet + bytes(9_000))
            self.assertEqual(transcript_in(heard), text)
        heard = Client(self.base).dictate(pcm_of("meeting_correction.wav")[:32_000])
        self.assertEqual(transcript_in(heard), mock.UNRECOGNIZED, "half a clip is not the clip")

    def test_configured_transcripts_win(self) -> None:
        pcm = pcm_of("context_continuation.wav")
        self.control("configure", {"transcripts": {str(len(pcm)): "By length."}})
        self.assertEqual(transcript_in(Client(self.base).dictate(pcm)), "By length.")
        self.control("configure", {"transcript": "Always.", "next_transcripts": ["Once, na\u00efve \U0001f600"]})
        self.assertEqual(transcript_in(Client(self.base).dictate(pcm)), "Once, na\u00efve \U0001f600")
        self.assertEqual(transcript_in(Client(self.base).dictate(pcm)), "Always.")
        self.control("reset")
        self.assertEqual(transcript_in(Client(self.base).dictate(pcm)), CONTEXT)

    def test_replies_resume_after_the_last_one_received(self) -> None:
        client = Client(self.base)
        client.open()
        client.upload(CONFIG, audio(pcm_of("context_continuation.wav")), mock.END_OF_AUDIO)
        self.assertEqual([entry[0] for entry in parse_frames(client.listen(aid=2).read())], [3, 4])

    def test_rejects_a_client_that_breaks_the_protocol(self) -> None:
        self.assertEqual(Client(self.base).open(CVER="21").status, 400)
        client = Client(self.base)
        client.open()
        self.assertEqual(client.upload(audio(b"\0\0")).status, 400, "configuration comes first")
        self.assertEqual(client.upload(CONFIG, ofs=3).status, 400, "wrong offset")
        self.assertEqual(client.upload(CONFIG).status, 200)
        self.assertEqual(client.upload(b"\xff").status, 400, "not protobuf")
        client.sid = "unknown"
        self.assertEqual(client.listen().status, 400)
        self.assertEqual(len(self.control("stats")["protocol_errors"]), 5)


class Faults(ServerTest):
    def dictate(self) -> str:
        return transcript_in(Client(self.base).dictate(pcm_of("context_continuation.wav")))

    def test_http_errors_and_recovery(self) -> None:
        for mode, status in (("http_500", 500), ("http_503", 503)):
            self.control("configure", {"mode": mode})
            self.assertEqual(Client(self.base).open().status, status)
        self.control("configure", {"mode": "ok"})
        self.assertEqual(self.dictate(), CONTEXT)

    def test_a_fault_can_be_limited_to_some_sessions(self) -> None:
        self.control("configure", {"mode": "http_503", "fault_sessions": 2})
        self.assertEqual([Client(self.base).open().status for _ in range(3)], [503, 503, 200])

    def test_connection_reset(self) -> None:
        self.control("configure", {"mode": "connection_reset"})
        with self.assertRaises(ConnectionError):
            Client(self.base).open()

    def test_mid_stream_drop_cuts_a_reply_in_half(self) -> None:
        self.control("configure", {"mode": "mid_stream_drop"})
        with self.assertRaises((ConnectionError, http.client.IncompleteRead)):
            self.dictate()

    def test_an_outage_reaches_sessions_already_open(self) -> None:
        client = Client(self.base)
        client.open()
        client.upload(CONFIG)
        listening = client.listen()
        self.control("configure", {"mode": "http_503"})
        with self.assertRaises((ConnectionError, http.client.IncompleteRead)):
            listening.read()
        self.assertEqual(client.upload(audio(b"\0\0")).status, 503)

    def test_slow_replies_are_late_but_whole(self) -> None:
        self.control("configure", {"mode": "slow_ms", "slow_ms": 400})
        start = time.monotonic()
        self.assertEqual(self.dictate(), CONTEXT)
        self.assertGreaterEqual(time.monotonic() - start, 0.4)

    def test_a_timeout_holds_the_request_until_the_settings_change(self) -> None:
        self.control("configure", {"mode": "timeout"})
        outcome = []

        def attempt() -> None:
            try:
                Client(self.base).open()
            except ConnectionError as error:
                outcome.append(error)

        thread = threading.Thread(target=attempt)
        thread.start()
        thread.join(0.6)
        self.assertTrue(thread.is_alive(), "still waiting")
        self.control("reset")
        thread.join(5)
        self.assertEqual(len(outcome), 1)

    def test_bad_settings_are_refused(self) -> None:
        for bad in ({"mode": "nope"}, {"typo": 1}, {"slow_ms": "1"}, {"fault_sessions": 0}, {"tripwire": 1}):
            with self.subTest(bad), self.assertRaises(urllib.error.HTTPError) as caught:
                self.control("configure", bad)
            self.assertEqual(caught.exception.code, 400)
            caught.exception.close()
        self.assertEqual(self.control("stats")["settings"]["mode"], "ok")


class Tripwire(ServerTest):
    def test_counts_every_speech_request_while_armed_even_across_a_reset(self) -> None:
        Client(self.base).dictate(pcm_of("context_continuation.wav"))
        self.assertEqual(self.control("stats")["tripwire"], {"armed": 0, "violations": 0})

        self.control("configure", {"tripwire": True})
        self.get("/models/parakeet-v3/config.json").close()
        self.assertEqual(self.control("stats")["tripwire"], {"armed": 1, "violations": 0})
        # Even a request that goes no further, or is malformed, has reached the cloud.
        self.control("configure", {"mode": "http_503"})
        Client(self.base).open()
        Client(self.base).open(CVER="1")
        self.control("reset")
        Client(self.base).open()
        stats = self.control("stats")
        self.assertEqual(stats["tripwire"], {"armed": 1, "violations": 2})
        self.assertEqual(stats["speech_requests"], 1)


class Downloads(ServerTest):
    PATH = "/models/parakeet-v3/config.json"

    def test_modes(self) -> None:
        with self.get(self.PATH) as response:
            good = response.read()
        self.control("configure", {"model_mode": "corrupt"})
        with self.get(self.PATH) as response:
            bad = response.read()
        self.assertEqual(len(good), len(bad))
        self.assertNotEqual(good, bad)
        self.control("configure", {"model_mode": "http_500"})
        with self.assertRaises(urllib.error.HTTPError) as caught:
            self.get(self.PATH)
        caught.exception.close()
        self.control("configure", {"model_mode": "stall"})
        with self.get(self.PATH) as response:
            self.assertEqual(int(response.headers["Content-Length"]), len(good))
            self.assertEqual(response.read(len(good) // 4), good[: len(good) // 4])
            self.control("reset")
            with self.assertRaises((ConnectionError, http.client.IncompleteRead)):
                response.read()
        self.get(self.PATH).close()
        self.assertEqual(self.control("stats")["model_requests"], 1, "counted since the reset")

    def test_serves_real_files_when_it_has_them(self) -> None:
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder, "parakeet-v3", "config.json")
            path.parent.mkdir()
            path.write_bytes(b"real")
            self.server.state.models_dir = Path(folder)
            with self.get(self.PATH) as response:
                self.assertEqual(response.read(), b"real")

    def test_release(self) -> None:
        self.control("configure", {"release_version": "99.0.0"})
        with self.get("/releases/latest") as response:
            release = json.load(response)
        self.assertEqual(release["tag_name"], "v99.0.0")
        self.assertEqual(len(release["assets"]), 3)
        for asset in release["assets"]:
            with urllib.request.urlopen(asset["browser_download_url"], timeout=10) as response:
                self.assertEqual(len(response.read()), asset["size"])
        self.assertEqual(self.control("stats")["update_requests"], 1)


@unittest.skipUnless(shutil.which("cargo"), "cargo is not installed")
class RealRustClient(ServerTest):
    """Runs GoogleSpeechSession itself, streaming and replaying a clip."""

    binary: str

    @classmethod
    def setUpClass(cls) -> None:
        # Build once, then run the binary directly for each case.
        built = subprocess.run(
            ["cargo", "test", "--lib", "--no-run", "--message-format=json",
             "--manifest-path", str(ROOT / "crates/yap-core/Cargo.toml")],
            stdout=subprocess.PIPE, check=True, text=True,
        )
        messages = [json.loads(line) for line in built.stdout.splitlines() if line.startswith("{")]
        cls.binary = [m["executable"] for m in messages if m.get("executable")][-1]

    def run_client(self, clip: str) -> dict:
        done = subprocess.run(
            [self.binary, "--exact", "google_speech::tests::real_session_against_a_test_server", "--nocapture"],
            env={**os.environ, "YAP_SPEECH_ENDPOINT": self.base + mock.SPEECH_PATH,
                 "YAP_SPEECH_TEST_WAV": str(generate_fixtures.AUDIO_DIR / clip)},
            capture_output=True, text=True, timeout=60,
        )
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)
        lines = [line.split("=", 1) for line in done.stdout.splitlines()]
        return {pair[0]: pair[1] for pair in lines if pair[0] in ("streamed", "replayed")}

    def test_every_transcript_arrives(self) -> None:
        for clip, text in (
            ("meeting_correction.wav", MEETING),
            ("negation_and_flags.wav", "Do not run --force without 3 backups at 10.30."),
            ("context_continuation.wav", CONTEXT),
            ("silence.wav", ""),
            ("bench_10s.wav", "This is the ten second benchmark recording."),
        ):
            with self.subTest(clip):
                expected = f"Ok({json.dumps(text)})"
                self.assertEqual(self.run_client(clip), {"streamed": expected, "replayed": expected})
                heard = self.control("stats")["last_session"]
                self.assertEqual(heard["audio_bytes"], len(pcm_of(clip)))
        stats = self.control("stats")
        self.assertEqual((stats["speech_sessions"], stats["completed_sessions"]), (10, 10))
        self.assertEqual(stats["protocol_errors"], [])

    def test_faults_reach_the_client_as_errors(self) -> None:
        for mode, error in (
            ("http_503", "Err(HttpStatus(503"),
            ("connection_reset", "Err(Transport("),
            ("mid_stream_drop", "Err(Transport("),
        ):
            with self.subTest(mode):
                self.control("configure", {"mode": mode})
                for outcome in self.run_client("context_continuation.wav").values():
                    self.assertTrue(outcome.startswith(error), outcome)


if __name__ == "__main__":
    unittest.main()
