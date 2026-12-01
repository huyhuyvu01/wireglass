"""Black-box framing and recorded HEVC decode checks. No USB device is needed."""

import io
from pathlib import Path
import struct
import subprocess
import sys
import unittest

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "sidecar"))
from wire import read_message, write_message


class Peer:
    def __init__(self, program, *args):
        self.process = subprocess.Popen(
            [sys.executable, str(ROOT / "sidecar" / program), *args],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE,
        )

    def close(self):
        self.process.stdin.close()
        try:
            self.process.wait(timeout=8)
        except subprocess.TimeoutExpired:
            self.process.kill()
            self.process.wait()
        self.process.stdout.close()

    def send(self, kind, **fields):
        write_message(self.process.stdin, {"type": kind, **fields})

    def until(self, kind, **matches):
        for _ in range(120):
            message = read_message(self.process.stdout)
            if message is None:
                raise AssertionError(f"peer closed while waiting for {kind}")
            header, payload = message
            if header["type"] == kind and all(header.get(k) == v for k, v in matches.items()):
                return header, payload
        raise AssertionError(f"peer did not send {kind} {matches}")


class ProtocolTest(unittest.TestCase):
    def test_framing(self):
        pipe = io.BytesIO()
        write_message(pipe, {"type": "video", "session": 9}, b"\x00\xff")
        pipe.seek(0)
        self.assertEqual(read_message(pipe), ({"type": "video", "session": 9, "v": 1}, b"\x00\xff"))
        self.assertIsNone(read_message(pipe))
        with self.assertRaises(ValueError):
            read_message(io.BytesIO(struct.pack(">II", 65537, 0)))
        with self.assertRaises(EOFError):
            read_message(io.BytesIO(b"\x00"))

    def test_recorded_session_rotation_and_restart(self):
        backend = Peer("backend.py", "--demo")
        self.addCleanup(backend.close)
        decoder = Peer("decode.py")
        self.addCleanup(decoder.close)
        backend.until("hello", backend="demo")
        backend.until("devices")
        backend.send("start", session=1, device="recorded")
        backend.until("state", state="live", session=1)

        def frame(rotation, width, height):
            header, payload = backend.until("video", session=1, rotation=rotation, keyframe=True)
            self.assertEqual(header["codec"], "hevc")
            self.assertEqual(header["format"], "annex_b")
            self.assertTrue(payload.startswith(b"\x00\x00\x00\x01"))
            write_message(decoder.process.stdin, {**header, "epoch": 1}, payload)
            frame, pixels = decoder.until("picture")
            decoder.until("decoded")
            self.assertEqual((frame["width"], frame["height"], frame["rotation"]), (width, height, rotation))
            self.assertEqual(len(pixels), width * height * 4)
            self.assertGreater(len(set(pixels)), 20)

        frame(0, 320, 660)
        backend.send("rotate", session=1, direction="right")
        backend.until("rotation", session=1, degrees=90)
        frame(90, 660, 320)
        backend.send("unknown", session=1)
        backend.until("error", code="bad_command", stage="protocol")
        backend.send("stop", session=1)
        backend.until("state", state="stopped", session=1)
        backend.send("start", session=2, device="recorded")
        backend.until("state", state="live", session=2)
        backend.until("video", session=2, rotation=0, keyframe=True)


if __name__ == "__main__":
    unittest.main()
