"""Black-box framing and recorded HEVC decode checks. No USB device is needed."""

from fractions import Fraction
import io
from pathlib import Path
import struct
import subprocess
import sys
import unittest

import av
from PIL import Image, ImageDraw

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "sidecar"))
from wire import read_message, write_message


def encode_hevc(image):
    encoder = av.CodecContext.create("libx265", "w")
    encoder.width, encoder.height = image.size
    encoder.pix_fmt = "yuv420p"
    encoder.time_base = Fraction(1, 24)
    encoder.options = {
        "preset": "ultrafast", "tune": "zerolatency",
        "x265-params": "log-level=error:pools=1:frame-threads=1:keyint=1:repeat-headers=1",
    }
    frame = av.VideoFrame.from_image(image)
    frame.pts = 0
    return b"".join(bytes(packet) for packet in encoder.encode(frame) + encoder.encode())


def hevc_keyframe(width, height, banner=False, padding=(0, 0), noisy_padding=False):
    image = Image.new("RGB", (width, height), (28, 52, 68))
    right, bottom = padding
    image.paste((0, 0, 0), (width - right, 0, width, height))
    image.paste((0, 0, 0), (0, height - bottom, width, height))
    if noisy_padding:
        # A few nonblack samples in the padding, like the spill seen during motion.
        mid_x, mid_y = width // 2, height // 2
        spill_x, spill_y = width // 14, height // 14
        image.paste((60, 54, 48), (width - right, mid_y - spill_y, width, mid_y + spill_y))
        image.paste((60, 54, 48), (mid_x - spill_x, height - bottom, mid_x + spill_x, height))
    if banner:
        draw = ImageDraw.Draw(image)
        draw.rounded_rectangle((width // 6, height // 10, width * 5 // 6, height // 5),
                               radius=20, fill=(222, 235, 242))
    return encode_hevc(image)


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

    def test_portrait_icons_stay_fixed_during_scrolling_and_resolution_changes(self):
        decoder = Peer("decode.py")
        self.addCleanup(decoder.close)

        def feed(height, card=False, half=False):
            image = Image.new("RGB", (1280, height), "black")
            if card:
                # The card's dark margins look like right and bottom padding.
                image.paste((65, 65, 65), (200, 820, 1256, 2728))
            # Fixed status icon and bottom control on a 1280 x 2768 screen.
            image.paste("white", (1090, 44, 1166, 84))
            image.paste("white", (1120, 2480, 1200, 2560))
            if half:
                image = image.resize((640, height // 2))
            return encode_hevc(image)

        dark = feed(2768)
        scrolling = feed(2768, card=True)
        resized = feed(2784, card=True, half=True)
        for sequence, packet in enumerate([dark, scrolling, resized, dark]):
            with self.subTest(sequence=sequence):
                write_message(decoder.process.stdin, {
                    "type": "video", "session": 1, "epoch": 1, "codec": "hevc",
                    "rotation": 0, "display_width": 1284, "display_height": 2778,
                    "received_us": sequence,
                }, packet)
                picture, pixels = decoder.until("picture")
                decoder.until("decoded")
                self.assertEqual((picture["display_width"], picture["display_height"]), (1284, 2778))
                size = picture["width"], picture["height"]
                self.assertEqual(size, (740, 1600))
                frame = Image.frombytes("RGBA", size, pixels, "raw", "BGRA")
                icons = frame.getchannel("G").point(lambda value: 255 if value > 160 else 0)
                bounds = icons.getbbox()
                self.assertIsNotNone(bounds)
                # Allow one output pixel of rounding when the stream resizes.
                expected_bounds = (round(1090 * 740 / 1280), round(44 * 1600 / 2768),
                                   round(1200 * 740 / 1280), round(2560 * 1600 / 2768))
                for actual, expected in zip(bounds, expected_bounds):
                    self.assertAlmostEqual(actual, expected, delta=1)

    def test_landscape_display_size_is_stable_during_notification(self):
        decoder = Peer("decode.py")
        self.addCleanup(decoder.close)
        full = hevc_keyframe(1280, 2784)
        notification = hevc_keyframe(1280, 2768, banner=True, padding=(0, 40))
        # The decoder may also report a height that isn't macroblock aligned.
        unaligned = hevc_keyframe(1280, 2764, banner=True, padding=(0, 40))
        upright = hevc_keyframe(2768, 1280, padding=(40, 0))

        pictures = []
        for sequence, (packet, rotation) in enumerate([
            (full, -90), (notification, -90), (full, -90), (unaligned, -90), (upright, -90), (full, 0),
        ]):
            write_message(decoder.process.stdin, {
                "type": "video", "session": 1, "epoch": 1, "codec": "hevc",
                "rotation": rotation, "display_width": 1284, "display_height": 2778,
                "received_us": sequence,
            }, packet)
            picture, pixels = decoder.until("picture")
            decoder.until("decoded")
            self.assertEqual(len(pixels), picture["width"] * picture["height"] * 4)
            self.assertEqual(picture["rotation"], rotation % 360)
            if rotation:
                with self.subTest(sequence=sequence):
                    width, height = picture["width"], picture["height"]
                    self.assertEqual((width, height), (1600, 740))
                    edge = (height // 2 * width + width - 2) * 4
                    self.assertGreater(pixels[edge + 1], 24)
            pictures.append(picture)

        # Encoder size changes must not change the mirror's fitted display.
        self.assertEqual(
            [(picture.get("display_width", picture["width"]),
              picture.get("display_height", picture["height"])) for picture in pictures],
            [(2778, 1284)] * 5 + [(1284, 2778)],
        )

    def test_encoder_padding_does_not_become_a_landscape_gap_after_rotation(self):
        decoder = Peer("decode.py")
        self.addCleanup(decoder.close)
        full = hevc_keyframe(1280, 2768)
        padded = hevc_keyframe(1280, 2768, padding=(16, 16))

        for sequence, (packet, rotation) in enumerate([
            (full, -90), (full, 0), (padded, -90), (padded, 90),
        ]):
            with self.subTest(rotation=rotation, after_portrait=sequence >= 2):
                write_message(decoder.process.stdin, {
                    "type": "video", "session": 1, "epoch": 1, "codec": "hevc",
                    "rotation": rotation, "display_width": 1284, "display_height": 2778,
                    "received_us": sequence,
                }, packet)
                picture, pixels = decoder.until("picture")
                decoder.until("decoded")
                display = (2778, 1284) if rotation else (1284, 2778)
                self.assertEqual((picture["display_width"], picture["display_height"]), display)
                self.assertEqual(picture["rotation"], rotation % 360)
                width, height = picture["width"], picture["height"]
                row = height - 1 if rotation == 90 else 0
                sample = (row * width + width // 2) * 4
                # Downscaling can darken the edge pixel. Padding is near black.
                self.assertGreater(pixels[sample + 1], 24)
                if rotation:
                    column = 0 if rotation == 90 else width - 1
                    sample = (height // 2 * width + column) * 4
                    self.assertGreater(pixels[sample + 1], 24)

    def test_decoder_preserves_a_wide_black_border(self):
        decoder = Peer("decode.py")
        self.addCleanup(decoder.close)
        packet = hevc_keyframe(320, 656, padding=(32, 0))
        write_message(decoder.process.stdin, {
            "type": "video", "session": 1, "epoch": 1, "codec": "hevc",
            "rotation": -90, "display_width": 320, "display_height": 656,
            "received_us": 0,
        }, packet)
        picture, pixels = decoder.until("picture")
        self.assertEqual((picture["width"], picture["height"]), (656, 320))
        sample = picture["width"] // 2 * 4
        self.assertEqual(pixels[sample:sample + 3], b"\0\0\0")

    def test_landscape_padding_does_not_flash_when_motion_adds_edge_noise(self):
        decoder = Peer("decode.py")
        self.addCleanup(decoder.close)
        full = hevc_keyframe(1280, 2768)
        padded = hevc_keyframe(1280, 2768, padding=(16, 40))
        moving = hevc_keyframe(1280, 2768, banner=True, padding=(16, 40), noisy_padding=True)
        for sequence, packet in enumerate([full, padded, moving, padded, full]):
            with self.subTest(sequence=sequence):
                write_message(decoder.process.stdin, {
                    "type": "video", "session": 1, "epoch": 1, "codec": "hevc",
                    "rotation": -90, "display_width": 1284, "display_height": 2778,
                    "received_us": sequence,
                }, packet)
                picture, pixels = decoder.until("picture")
                decoder.until("decoded")
                self.assertEqual((picture["display_width"], picture["display_height"]), (2778, 1284))
                width, height = picture["width"], picture["height"]
                top = width // 3 * 4
                right = (height // 3 * width + width - 1) * 4
                self.assertGreater(pixels[top + 1], 24, "top edge shows padding")
                self.assertGreater(pixels[right + 1], 24, "right edge shows padding")

    def test_landscape_keeps_the_crop_when_the_game_edge_goes_dim(self):
        decoder = Peer("decode.py")
        self.addCleanup(decoder.close)
        padded = hevc_keyframe(1280, 2768, padding=(0, 40))
        resized = hevc_keyframe(1280, 2784)
        dim_image = Image.new("RGB", (1280, 2768), (14, 14, 14))
        dim_image.paste((0, 0, 0), (0, 2728, 1280, 2768))
        dim = encode_hevc(dim_image)
        full_image = Image.new("RGB", (1280, 2768), (28, 52, 68))
        full_image.paste((220, 140, 60), (0, 2756, 1280, 2768))
        full = encode_hevc(full_image)

        for sequence, (packet, minimum_green) in enumerate([
            (padded, 24), (resized, 24), (dim, 8), (full, 100),
        ]):
            with self.subTest(sequence=sequence):
                write_message(decoder.process.stdin, {
                    "type": "video", "session": 1, "epoch": 1, "codec": "hevc",
                    "rotation": -90, "display_width": 1284, "display_height": 2778,
                    "received_us": sequence,
                }, packet)
                picture, pixels = decoder.until("picture")
                decoder.until("decoded")
                width, height = picture["width"], picture["height"]
                right = (height // 2 * width + width - 2) * 4
                self.assertGreater(pixels[right + 1], minimum_green)


if __name__ == "__main__":
    unittest.main()
