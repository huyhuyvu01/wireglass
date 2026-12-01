"""A prerecorded stream sent through the same video frames and decode path as USB."""

import asyncio
import contextlib
import time
from pathlib import Path

import av

FIXTURE = Path(__file__).resolve().parents[1] / "fixtures/viewer.hevc"


class DemoBackend:
    def __init__(self, send):
        self.send = send
        self.task = None
        self.session = None
        self.rotation = 0

    async def discover(self):
        await self.send("devices", devices=[{
            "id": "recorded", "name": "Recorded stream", "transport": "demo",
        }])
        await asyncio.Future()

    async def stop(self):
        if self.task is not None:
            self.task.cancel()
            with contextlib.suppress(asyncio.CancelledError):
                await self.task
            self.task = None

    async def stream(self, session):
        try:
            await self.send("state", session=session, state="live", codec_profile="HEVC Main")
            started = asyncio.get_running_loop().time()
            index = 0
            seen_rotation = None
            while True:
                with av.open(str(FIXTURE), format="hevc") as recording:
                    for packet in recording.demux(video=0):
                        if not packet.size:
                            continue
                        await asyncio.sleep(max(0, started + index / 24 - asyncio.get_running_loop().time()))
                        if seen_rotation != self.rotation:
                            seen_rotation = self.rotation
                            await self.send("rotation", session=session, degrees=seen_rotation,
                                            width=320, height=660)
                        await self.send("video", bytes(packet), session=session, codec="hevc",
                                        codec_profile="HEVC Main", format="annex_b",
                                        keyframe=packet.is_keyframe, rtp_timestamp=(index * 1000) % 2**32,
                                        received_us=time.monotonic_ns() // 1000, rotation=seen_rotation,
                                        display_width=320, display_height=660)
                        index += 1
        except Exception as exc:
            await self.send("error", session=session, stage="setup", code="demo_failed", message=str(exc))

    async def command(self, header):
        op, session = header["type"], header["session"]
        if op == "start" and header["device"] == "recorded":
            await self.stop()
            self.session = session
            self.rotation = 0
            self.task = asyncio.create_task(self.stream(session))
        elif session == self.session and op == "stop":
            await self.stop()
            await self.send("state", session=session, state="stopped")
        elif session == self.session and op == "rotate":
            direction = header["direction"]
            if direction not in ("left", "right"):
                raise ValueError("invalid rotation direction")
            self.rotation = (self.rotation + (90 if direction == "right" else -90)) % 360
