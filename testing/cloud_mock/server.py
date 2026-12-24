#!/usr/bin/env python3
"""A local stand-in for everything Yap contacts: speech recognition, model downloads and releases.

    server.py [--port 8765] [--models-dir DIR]

Prints one JSON line with its base URL, then serves until stopped. Point Yap at it with:

    YAP_SPEECH_ENDPOINT     <base>/s3web/prod/streaming/channel
    YAP_LOCAL_ASR_BASE_URL  <base>/models
    YAP_CLEANUP_MODEL_URL   <base>/models/cleanup/HexCleanupTagger-3-onnx.zip
    update check            <base>/releases/latest

Control, all under <base>/__control/:

    POST configure   change any of the settings in `Settings`; the rest stay as they are
    POST reset       back to the defaults, with counters at zero
    GET  stats       counters, the last speech session and the tripwire

`tripwire: true` marks a stretch in which no audio may leave the computer. Speech requests during it
count as violations, which `reset` does not clear, so a runner can't lose them by accident.

It speaks the subset of Google's WebChannel protocol that GoogleSpeechClient.swift and
google_speech.rs use, and rejects requests that break it, so a client that drifts fails here too.
"""
from __future__ import annotations

import argparse
import array
import base64
import binascii
import hashlib
import json
import os
import select
import socket
import struct
import sys
import threading
import time
import wave
from dataclasses import asdict, dataclass, field, fields
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs, parse_qsl, urlsplit

FIXTURES = Path(__file__).resolve().parent.parent / "fixtures"
SPEECH_PATH = "/s3web/prod/streaming/channel"
REPLY_FIELD = 1_253_625
AUDIO_FIELD = 293_101
END_OF_AUDIO = b"\x18\x01"
# Replies captured from the real service; GoogleSpeechClient's own tests use the same bytes.
PROGRESS = bytes.fromhex("2800ca8fe4040e120c080010c0a3860118c0a38601")
SILENCE = bytes.fromhex("2801ca8fe404180a1608011a08080010001a020a002a08080010001a020a00")
END = bytes.fromhex("08012803")

SPEECH_MODES = (
    "ok",
    "http_500",
    "http_503",
    "connection_reset",
    "timeout",
    "mid_stream_drop",
    "slow_ms",
)
DOWNLOAD_MODES = ("ok", "corrupt", "stall", "http_500")
RELEASE_MODES = ("ok", "http_500", "timeout")
UNRECOGNIZED = "Unrecognized test audio."
FRAME = 320  # 20 ms at 16 kHz
HOLD_SECONDS = 120
SESSION_SECONDS = 180


@dataclass
class Settings:
    """What `configure` accepts."""

    mode: str = "ok"
    # Reply delay for mode "slow_ms", in milliseconds.
    slow_ms: int = 1_000
    # Number of sessions the mode applies to before it returns to "ok". None means until changed.
    fault_sessions: int | None = None
    # Answer for every session. None means recognize the clip.
    transcript: str | None = None
    # Answers for the next sessions, one each, before anything else.
    next_transcripts: list = field(default_factory=list)
    # Extra answers by SHA-256 of the PCM or by its length in bytes.
    transcripts: dict = field(default_factory=dict)
    model_mode: str = "ok"
    release_mode: str = "ok"
    # Version of the newest release. The default is older than any build, so there is no update.
    release_version: str = "0.0.1"
    tripwire: bool = False

    def changed(self, changes: object) -> "Settings":
        if not isinstance(changes, dict):
            raise ValueError("expected a JSON object")
        known = {f.name for f in fields(self)}
        unknown = sorted(set(changes) - known)
        if unknown:
            raise ValueError(f"unknown settings {unknown}; known: {sorted(known)}")
        new = Settings(**{**asdict(self), **changes})
        for name, allowed in (
            ("mode", SPEECH_MODES),
            ("model_mode", DOWNLOAD_MODES),
            ("release_mode", RELEASE_MODES),
        ):
            if getattr(new, name) not in allowed:
                raise ValueError(f"{name} must be one of {allowed}")
        if type(new.slow_ms) is not int or new.slow_ms < 0:
            raise ValueError("slow_ms must be a number of milliseconds")
        if new.fault_sessions is not None and (type(new.fault_sessions) is not int or new.fault_sessions < 1):
            raise ValueError("fault_sessions must be a positive number or null")
        if not (new.transcript is None or isinstance(new.transcript, str)):
            raise ValueError("transcript must be text or null")
        if not isinstance(new.next_transcripts, list) or not all(
            isinstance(text, str) for text in new.next_transcripts
        ):
            raise ValueError("next_transcripts must be a list of text")
        if not isinstance(new.transcripts, dict) or not isinstance(new.tripwire, bool):
            raise ValueError("transcripts must be an object and tripwire true or false")
        return new


def varint(value: int) -> bytes:
    out = bytearray()
    while value >= 0x80:
        out.append(value & 0x7F | 0x80)
        value >>= 7
    out.append(value)
    return bytes(out)


def proto(number: int, payload: bytes) -> bytes:
    """A length-delimited protobuf field."""
    return varint(number << 3 | 2) + varint(len(payload)) + payload


def parse_proto(data: bytes) -> dict[int, bytes]:
    """The length-delimited fields of a message. Raises ValueError if it is malformed."""
    found, at = {}, 0

    def read_varint() -> int:
        nonlocal at
        value = shift = 0
        while True:
            if at >= len(data) or shift > 63:
                raise ValueError("bad varint")
            byte = data[at]
            at += 1
            value |= (byte & 0x7F) << shift
            if byte < 0x80:
                return value
            shift += 7

    while at < len(data):
        key = read_varint()
        kind = key & 7
        if kind == 0:
            read_varint()
            continue
        size = {1: 8, 5: 4}.get(kind)
        if kind == 2:
            size = read_varint()
        if size is None or at + size > len(data):
            raise ValueError("bad field")
        if kind == 2:
            found.setdefault(key >> 3, data[at : at + size])
        at += size
    return found


def transcript_reply(text: str) -> bytes:
    """A final result, one token per word, as the service sends it."""
    if not text:
        return SILENCE
    words = [word if i == 0 else " " + word for i, word in enumerate(text.split(" "))]
    tokens = b"".join(proto(3, proto(1, word.encode())) for word in words)
    result = b"\x08\x01" + proto(3, b"\x08\x00" + tokens)
    return b"\x28\x02" + proto(REPLY_FIELD, proto(1, result))


def frame(entries: list) -> bytes:
    """`<length>\\n<json>`. ASCII only, so the length is the same in bytes and characters."""
    body = json.dumps(entries, separators=(",", ":")).encode("ascii") + b"\n"
    return str(len(body)).encode() + b"\n" + body


def envelope(pcm: bytes) -> list[int]:
    """Mean level of each 20 ms."""
    samples = array.array("h", pcm[: len(pcm) // 2 * 2])
    if sys.byteorder == "big":
        samples.byteswap()
    return [
        sum(map(abs, samples[i : i + FRAME])) // FRAME
        for i in range(0, len(samples) - FRAME + 1, FRAME)
    ]


def trim(levels: list[int]) -> list[int]:
    """Cuts the silence around a clip. "Silent" is relative, as a virtual microphone may add noise."""
    limit = max(60, max(levels, default=0) // 20)
    loud = [i for i, level in enumerate(levels) if level > limit]
    return levels[loud[0] : loud[-1] + 1] if loud else []


def similarity(a: list[int], b: list[int]) -> float:
    """Best correlation of two envelopes over small shifts, from -1 to 1."""
    best = -1.0
    for shift in range(-10, 11):
        x, y = a[max(0, shift) :], b[max(0, -shift) :]
        n = min(len(x), len(y))
        # Clips of clearly different length are different clips.
        if n < 10 or n < 0.8 * max(len(a), len(b)):
            continue
        x, y = x[:n], y[:n]
        mx, my = sum(x) / n, sum(y) / n
        spread = (sum((v - mx) ** 2 for v in x) * sum((v - my) ** 2 for v in y)) ** 0.5
        if spread:
            best = max(best, sum((v - mx) * (w - my) for v, w in zip(x, y)) / spread)
    return best


class Clips:
    """Recognizes the fixtures by their exact bytes, or by loudness over time if they were recorded
    through a virtual microphone."""

    def __init__(self) -> None:
        scenarios = json.loads((FIXTURES / "scenarios.json").read_text(encoding="utf-8"))
        self.exact: dict[str, tuple[str, str]] = {}
        self.shapes: list[tuple[str, str, list[int]]] = []
        for name, text in scenarios["fixtures"].items():
            path = FIXTURES / "audio" / name
            if not path.exists():
                continue
            with wave.open(str(path)) as wav:
                pcm = wav.readframes(wav.getnframes())
            self.exact[hashlib.sha256(pcm).hexdigest()] = (text, name)
            shape = trim(envelope(pcm))
            if shape:
                self.shapes.append((text, name, shape))

    def recognize(self, pcm: bytes, digest: str) -> tuple[str, str]:
        """The transcript and how it was found."""
        if digest in self.exact:
            text, name = self.exact[digest]
            return text, f"{name} (exact)"
        heard = trim(envelope(pcm))
        if not heard:
            return "", "silence"
        text, name, score = max(
            ((text, name, similarity(heard, shape)) for text, name, shape in self.shapes),
            key=lambda match: match[2],
            default=(UNRECOGNIZED, "", 0.0),
        )
        return (text, f"{name} ({score:.2f})") if score >= 0.8 else (UNRECOGNIZED, "unrecognized")


class Session:
    def __init__(self, sid: str, mode: str) -> None:
        self.sid = sid
        self.gsessionid = "g" + sid
        self.mode = mode
        self.pcm = bytearray()
        self.digest = hashlib.sha256()
        self.messages = 0
        self.uploads = 0
        self.ended = False
        self.used = time.monotonic()
        # Replies not yet acknowledged through AID, as (id, payload).
        self.replies: list[tuple[int, list]] = []
        self.changed = threading.Condition()

    def reply(self, *payloads: list) -> None:
        with self.changed:
            for payload in payloads:
                self.replies.append((self.replies[-1][0] + 1 if self.replies else 1, payload))
            self.changed.notify_all()


class State:
    def __init__(self, models_dir: Path | None = None) -> None:
        self.lock = threading.RLock()
        self.models_dir = models_dir
        self.clips = Clips()
        self.sessions: dict[str, Session] = {}
        self.tripwire_armed = 0
        self.tripwire_violations = 0
        self.total_speech_requests = 0
        self.total_completed_sessions = 0
        # Set and replaced on every change, to release requests that are being held open.
        self.wake = threading.Event()
        self.reset()

    def reset(self) -> None:
        with self.lock:
            self.settings = Settings()
            self.counts = {
                "speech_requests": 0,
                "speech_sessions": 0,
                "completed_sessions": 0,
                "model_requests": 0,
                "update_requests": 0,
                "other_requests": 0,
            }
            self.protocol_errors: list[str] = []
            self.last_session: dict | None = None
            self.release_held()

    def release_held(self) -> None:
        self.wake.set()
        self.wake = threading.Event()

    def configure(self, changes: object) -> dict:
        with self.lock:
            new = self.settings.changed(changes)
            if new.tripwire and not self.settings.tripwire:
                self.tripwire_armed += 1
            self.settings = new
            self.release_held()
            return asdict(new)

    def count(self, name: str) -> None:
        with self.lock:
            self.counts[name] += 1
            if name == "speech_requests":
                self.total_speech_requests += 1
                if self.settings.tripwire:
                    self.tripwire_violations += 1

    def protocol_error(self, message: str) -> None:
        with self.lock:
            if len(self.protocol_errors) < 50:
                self.protocol_errors.append(message)

    def stats(self) -> dict:
        with self.lock:
            return {
                **self.counts,
                "protocol_errors": list(self.protocol_errors),
                "last_session": self.last_session,
                "settings": asdict(self.settings),
                "tripwire": {
                    "armed": self.tripwire_armed,
                    "violations": self.tripwire_violations,
                },
                # Since the server started, whatever was reset in between.
                "total_speech_requests": self.total_speech_requests,
                "total_completed_sessions": self.total_completed_sessions,
            }

    def open_mode(self) -> str:
        """The mode for a new session, using up one of `fault_sessions`."""
        with self.lock:
            mode, left = self.settings.mode, self.settings.fault_sessions
            if mode != "ok" and left is not None:
                self.settings.fault_sessions = left - 1 or None
                if left == 1:
                    self.settings.mode = "ok"
            return mode

    def lasting_mode(self) -> str:
        """The mode for sessions already open. A fault limited to new sessions doesn't touch them."""
        with self.lock:
            return self.settings.mode if self.settings.fault_sessions is None else "ok"

    def add_session(self, mode: str) -> Session:
        with self.lock:
            # Cancelled dictations never finish, so drop old ones or a long soak would pile them up.
            oldest = time.monotonic() - SESSION_SECONDS
            self.sessions = {k: s for k, s in self.sessions.items() if s.used > oldest}
            session = Session(binascii.hexlify(os.urandom(12)).decode(), mode)
            self.sessions[session.sid] = session
            self.counts["speech_sessions"] += 1
            return session

    def finish(self, session: Session) -> None:
        """Answers a session whose audio is complete."""
        pcm, digest = bytes(session.pcm), session.digest.hexdigest()
        session.pcm.clear()
        with self.lock:
            settings = self.settings
            if settings.next_transcripts:
                text, match = settings.next_transcripts.pop(0), "next_transcripts"
            elif settings.transcript is not None:
                text, match = settings.transcript, "transcript"
            else:
                text = settings.transcripts.get(digest, settings.transcripts.get(str(len(pcm))))
                match = "transcripts"
        if text is None:
            text, match = self.clips.recognize(pcm, digest)
        with self.lock:
            self.last_session = {
                "audio_bytes": len(pcm),
                "audio_ms": len(pcm) // 32,
                "sha256": digest,
                "uploads": session.uploads,
                "match": match,
                "transcript": text,
            }
        encoded = [base64.b64encode(m).decode() for m in (PROGRESS, transcript_reply(text), END)]
        session.reply(*([message] for message in encoded), ["close"])


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    # Without this, delayed ACKs would add about 40 ms to every measured dictation.
    disable_nagle_algorithm = True
    timeout = 600
    server: "MockServer"

    @property
    def state(self) -> State:
        return self.server.state

    def log_message(self, format: str, *args: object) -> None:
        if self.server.verbose:
            super().log_message(format, *args)

    def do_GET(self) -> None:
        self.route()

    def do_POST(self) -> None:
        self.route()

    def route(self) -> None:
        url = urlsplit(self.path)
        length = self.headers.get("Content-Length", "0")
        body = self.rfile.read(int(length)) if length.isdigit() else b""
        path = url.path.rstrip("/")
        query = {key: values[0] for key, values in parse_qs(url.query).items()}
        try:
            if "/__control/" in path:
                self.control(path.rsplit("/", 1)[1], body)
            elif path == SPEECH_PATH or "VER" in query:
                self.speech(query, body)
            elif path.startswith("/models/"):
                self.state.count("model_requests")
                self.download(path)
            elif path.endswith("/releases/latest"):
                self.state.count("update_requests")
                self.release()
            elif path.startswith("/releases/download/"):
                self.send_bytes(filler(path.rsplit("/", 1)[1]))
            else:
                self.state.count("other_requests")
                self.send_json({"error": f"unknown path {path}"}, 404)
        except (BrokenPipeError, ConnectionResetError, ConnectionAbortedError):
            self.close_connection = True  # The client went away, as it does when cancelled.

    # Responses

    def send_bytes(self, body: bytes, status: int = 200, headers: dict | None = None) -> None:
        self.send_response(status)
        for name, value in {"Content-Type": "application/octet-stream", **(headers or {})}.items():
            self.send_header(name, value)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def send_json(self, value: object, status: int = 200) -> None:
        self.send_bytes(json.dumps(value).encode(), status, {"Content-Type": "application/json"})

    def send_chunk(self, data: bytes) -> None:
        self.wfile.write(f"{len(data):x}\r\n".encode() + data + b"\r\n")

    def drop(self) -> None:
        """Resets the connection instead of closing it cleanly."""
        self.close_connection = True
        self.connection.setsockopt(socket.SOL_SOCKET, socket.SO_LINGER, struct.pack(LINGER, 1, 0))
        self.connection.close()

    def client_left(self) -> bool:
        try:
            readable, _, _ = select.select([self.connection], [], [], 0)
            return bool(readable) and not self.connection.recv(1, socket.MSG_PEEK)
        except (OSError, ValueError):
            return True

    def hold(self) -> None:
        """Says nothing until the client gives up or the settings change."""
        wake, until = self.state.wake, time.monotonic() + HOLD_SECONDS
        while time.monotonic() < until and not wake.wait(0.1) and not self.client_left():
            pass
        self.drop()

    def fault(self, mode: str) -> bool:
        """Carries out a fault that replaces the whole response."""
        if mode in ("http_500", "http_503"):
            self.send_json({"error": f"simulated {mode}"}, int(mode[5:]))
        elif mode == "connection_reset":
            self.drop()
        elif mode == "timeout":
            self.hold()
        else:
            return False
        return True

    # Control

    def control(self, action: str, body: bytes) -> None:
        if action == "stats" and self.command == "GET":
            self.send_json(self.state.stats())
        elif action == "reset" and self.command == "POST":
            self.state.reset()
            self.send_json({"ok": True})
        elif action == "configure" and self.command == "POST":
            try:
                self.send_json(self.state.configure(json.loads(body or b"{}")))
            except (ValueError, TypeError) as error:
                self.send_json({"error": str(error)}, 400)
        else:
            self.send_json({"error": "use GET stats, POST reset or POST configure"}, 404)

    # Speech

    def reject(self, message: str) -> None:
        self.state.protocol_error(f"{self.command}: {message}")
        self.send_json({"error": message}, 400)

    def speech(self, query: dict, body: bytes) -> None:
        self.state.count("speech_requests")
        if query.get("VER") != "8":
            return self.reject("VER must be 8")
        if "SID" not in query:
            return self.open_session(query, body)
        session = self.state.sessions.get(query["SID"])
        if session is None or query.get("gsessionid") != session.gsessionid:
            return self.reject("unknown session")
        session.used = time.monotonic()
        if not query.get("AID", "").isdigit():
            return self.reject("AID must be the last reply received")
        if self.fault(session.mode) or self.fault(self.state.lasting_mode()):
            return None
        if self.command == "GET":
            return self.back_channel(session, query)
        return self.upload(session, query, body)

    def open_session(self, query: dict, body: bytes) -> None:
        wanted = {"RID": "10000", "CVER": "22", "X-HTTP-Session-Id": "gsessionid"}
        if self.command != "POST" or any(query.get(k) != v for k, v in wanted.items()):
            return self.reject(f"a session opens with a POST with {wanted}")
        if not self.headers.get("x-goog-api-key"):
            return self.reject("x-goog-api-key is missing")
        if self.headers.get("x-webchannel-content-type") != "application/x-protobuf":
            return self.reject("x-webchannel-content-type must be application/x-protobuf")
        if body != b"count=0":
            return self.reject("a session opens with count=0")
        mode = self.state.open_mode()
        if self.fault(mode):
            return None
        session = self.state.add_session(mode)
        opened = frame([[0, ["c", session.sid, "", 8, 12, 30_000]]])
        return self.send_bytes(
            opened, 200, {"Content-Type": "text/plain", "X-HTTP-Session-Id": session.gsessionid}
        )

    def upload(self, session: Session, query: dict, body: bytes) -> None:
        if not query.get("RID", "").isdigit():
            return self.reject("RID must be a number")
        if self.headers.get("Content-Type") != "application/x-www-form-urlencoded":
            return self.reject("uploads must be form-encoded")
        form = dict(parse_qsl(body.decode("ascii", "replace"), keep_blank_values=True))
        if form.get("ofs") != str(session.messages):
            return self.reject(f"ofs is {form.get('ofs')}, expected {session.messages}")
        try:
            messages = [
                base64.b64decode(form[f"req{i}___data__"], validate=True)
                for i in range(int(form["count"]))
            ]
            for message in messages:
                self.receive(session, message)
        except (KeyError, ValueError) as error:
            return self.reject(f"bad upload: {error!r}")
        session.uploads += 1
        if session.ended:
            self.state.finish(session)
        last = session.replies[-1][0] if session.replies else 0
        return self.send_bytes(frame([1, last, 0]), 200, {"Content-Type": "text/plain"})

    def receive(self, session: Session, message: bytes) -> None:
        if session.ended:
            raise ValueError("message after the end of the audio")
        if session.messages == 0:
            if parse_proto(message).get(1) != b"beyond-a2a-recognizer":
                raise ValueError("the first message must be the configuration")
        elif message == END_OF_AUDIO:
            session.ended = True
        else:
            pcm = parse_proto(parse_proto(message).get(AUDIO_FIELD, b"")).get(1)
            if not pcm or len(pcm) % 2:
                raise ValueError("expected 16-bit audio")
            session.pcm += pcm
            session.digest.update(pcm)
        session.messages += 1

    def back_channel(self, session: Session, query: dict) -> None:
        if query.get("RID") != "rpc" or query.get("TYPE") != "xmlhttp":
            return self.reject("the back channel needs RID=rpc and TYPE=xmlhttp")
        self.send_response(200)
        self.send_header("Content-Type", "text/plain")
        self.send_header("Transfer-Encoding", "chunked")
        self.end_headers()
        sent = int(query["AID"])
        noop_at = time.monotonic() + 15
        while True:
            with session.changed:
                session.changed.wait_for(lambda: session.replies and session.replies[-1][0] > sent, 0.25)
                due = [[number, payload] for number, payload in session.replies if number > sent]
            if not due:
                if self.client_left():
                    self.close_connection = True
                    return None
                if self.fault_mid_stream(self.state.lasting_mode()):
                    return None
                if time.monotonic() >= noop_at:
                    # Not a reply, so it repeats the last ID instead of using up a new one.
                    self.send_chunk(frame([[sent, ["noop"]]]))
                    noop_at = time.monotonic() + 15
                continue
            mode = session.mode if session.mode != "ok" else self.state.lasting_mode()
            if mode == "slow_ms":
                self.state.wake.wait(self.state.settings.slow_ms / 1000)
            for number, payload in due:
                data = frame([[number, payload]])
                # Frames don't line up with chunks in reality either.
                middle = len(data) // 2
                self.send_chunk(data[:middle])
                if mode == "mid_stream_drop" and number == due[0][0]:
                    return self.drop()
                self.send_chunk(data[middle:])
                sent = number
                if payload == ["close"]:
                    self.wfile.write(b"0\r\n\r\n")
                    with self.state.lock:
                        self.state.sessions.pop(session.sid, None)
                        self.state.counts["completed_sessions"] += 1
                        self.state.total_completed_sessions += 1
                    return None

    def fault_mid_stream(self, mode: str) -> bool:
        """An outage that starts while a session is open cuts its stream."""
        if mode in ("ok", "slow_ms", "mid_stream_drop", "timeout"):
            return False
        self.drop()
        return True

    # Downloads and releases

    def download(self, path: str) -> None:
        mode = self.state.settings.model_mode
        if self.fault(mode):
            return None
        parts = path.split("/")[2:]
        if len(parts) != 2 or ".." in parts:
            return self.send_json({"error": "expected /models/<model id>/<file>"}, 404)
        real = self.state.models_dir.joinpath(*parts) if self.state.models_dir else None
        if mode == "ok" and real and real.is_file():
            self.send_response(200)
            self.send_header("Content-Type", "application/octet-stream")
            self.send_header("Content-Length", str(real.stat().st_size))
            self.end_headers()
            with real.open("rb") as source:
                while block := source.read(1 << 20):
                    self.wfile.write(block)
            return None
        data = filler("/".join(parts))
        if mode == "stall":
            self.send_response(200)
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data[: len(data) // 4])
            return self.hold()
        return self.send_bytes(data[::-1] if mode == "corrupt" else data)

    def release(self) -> None:
        settings = self.state.settings
        if self.fault(settings.release_mode):
            return None
        version = settings.release_version
        base = f"http://{self.headers.get('Host')}/releases"
        names = [
            f"yap-v{version}-linux-x86_64.tar.gz",
            f"yap-v{version}-windows-x64-setup.exe",
            f"yap-v{version}.dmg",
        ]
        return self.send_json(
            {
                "tag_name": f"v{version}",
                "name": f"Yap v{version}",
                "html_url": f"{base}/tag/v{version}",
                "body": "A release that only exists in tests.",
                "draft": False,
                "prerelease": False,
                "assets": [
                    {
                        "name": name,
                        "browser_download_url": f"{base}/download/v{version}/{name}",
                        "size": len(filler(name)),
                        "digest": "sha256:" + hashlib.sha256(filler(name)).hexdigest(),
                    }
                    for name in names
                ],
            }
        )


# `struct linger` holds shorts on Windows and ints elsewhere.
LINGER = "hh" if os.name == "nt" else "ii"


def filler(name: str) -> bytes:
    """128 KB that depend only on the name. Not a usable model or program."""
    return hashlib.sha256(name.encode()).digest() * 4_096


class MockServer(ThreadingHTTPServer):
    daemon_threads = True
    request_queue_size = 64

    def __init__(self, port: int = 0, models_dir: Path | None = None, verbose: bool = False) -> None:
        self.state = State(models_dir)
        self.verbose = verbose
        super().__init__(("127.0.0.1", port), Handler)

    @property
    def base_url(self) -> str:
        return f"http://127.0.0.1:{self.server_port}"

    def server_bind(self) -> None:
        # HTTPServer looks up the host's name here, which can take seconds on macOS.
        if os.name != "nt":
            self.socket.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        self.socket.bind(self.server_address)
        self.server_address = self.socket.getsockname()
        self.server_name, self.server_port = self.server_address[:2]

    def handle_error(self, request: object, client_address: object) -> None:
        # Cancelled dictations and simulated drops end connections abruptly.
        if not isinstance(sys.exc_info()[1], (ConnectionError, TimeoutError, OSError, ValueError)):
            super().handle_error(request, client_address)

    def __enter__(self) -> "MockServer":
        threading.Thread(target=self.serve_forever, args=(0.05,), daemon=True).start()
        return self

    def __exit__(self, *_: object) -> None:
        self.shutdown()
        self.state.release_held()
        self.server_close()


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--port", type=int, default=0, help="default: any free port")
    parser.add_argument(
        "--models-dir",
        type=Path,
        default=os.environ.get("YAP_TEST_MODELS_DIR"),
        help="serve real files from DIR/<model id>/<file> where they exist",
    )
    parser.add_argument("--verbose", action="store_true", help="log every request")
    args = parser.parse_args()
    server = MockServer(args.port, args.models_dir, args.verbose)
    print(json.dumps({"url": server.base_url}), flush=True)
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass
    return 0


if __name__ == "__main__":
    sys.exit(main())
