"""Inspect a live sidecar session. Coordinates are native HID units, 0–65535."""

import argparse
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "sidecar"))
from wire import read_message, write_message


def run(args):
    root = Path(__file__).resolve().parents[1]
    with subprocess.Popen([sys.executable, str(root / "sidecar/backend.py")],
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE) as child:
        started = False
        try:
            while message := read_message(child.stdout):
                header, payload = message
                kind = header["type"]
                if kind == "error":
                    raise SystemExit(f"{header['stage']}/{header['code']}: {header['message']}")
                if kind == "devices" and not started:
                    devices = header["devices"]
                    if not devices:
                        raise SystemExit("No USB device detected")
                    if len(devices) != 1:
                        raise SystemExit("Leave exactly one USB device attached for this probe")
                    device, = devices
                    print("USB:", {k: v for k, v in device.items() if k not in ("id", "name")}, flush=True)
                    write_message(child.stdin, {"type": "start", "session": 1, "device": device["id"]})
                    started = True
                if kind == "state":
                    print("State:", header["state"], header.get("message") or "", flush=True)
                    if header["state"] == "stopped":
                        return
                if kind == "rotation":
                    print("Rotation:", header["degrees"], "display:", header["width"], header["height"], flush=True)
                if kind == "video" and header["keyframe"] and not args.done:
                    args.done = True
                    print("Codec:", header["codec"], header["codec_profile"], "keyframe bytes:", len(payload), flush=True)
                    if args.capture:
                        from PIL import Image
                        with subprocess.Popen(
                            [sys.executable, str(root / "sidecar/decode.py")],
                            stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                        ) as decoder:
                            write_message(decoder.stdin, {**header, "epoch": 1}, payload)
                            decoder.stdin.close()
                            picture, raw = read_message(decoder.stdout, 64 * 1024 * 1024)
                            if picture["type"] != "picture":
                                raise SystemExit("Decoder did not return a picture for the keyframe")
                            size = (picture["width"], picture["height"])
                            Image.frombytes("RGBA", size, raw, "raw", "BGRA").save(args.capture)
                            print("Decoded size:", *size, flush=True)
                    if args.tap:
                        x, y = args.tap
                        for phase in ("down", "up"):
                            write_message(child.stdin, {"type": "touch", "session": 1,
                                                        "phase": phase, "x": x, "y": y})
                        print("Tap submitted:", x, y, flush=True)
                    if args.after:
                        remaining = args.after
                    else:
                        write_message(child.stdin, {"type": "stop", "session": 1})
                    continue
                if kind == "video" and args.done and args.after:
                    remaining -= 1
                    if not remaining:
                        write_message(child.stdin, {"type": "stop", "session": 1})
        finally:
            child.stdin.close()
            try:
                child.wait(timeout=12)
            except subprocess.TimeoutExpired:
                child.kill()


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--capture", type=Path)
    parser.add_argument("--tap", nargs=2, type=int)
    parser.add_argument("--after", type=int, default=0, help="Number of extra frames to wait for")
    parser.set_defaults(done=False)
    run(parser.parse_args())
