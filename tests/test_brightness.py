"""Check the optional dim request and its isolation from live video."""

import asyncio
from pathlib import Path
import sys
from types import SimpleNamespace
import unittest
from unittest.mock import AsyncMock, call, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "sidecar"))
import usb


class BrightnessTest(unittest.IsolatedAsyncioTestCase):
    def setUp(self):
        self.service_name = usb.IndigoHIDService.SERVICE_NAME
        self.services = {self.service_name: {}}
        self.mirror = usb.Mirror(SimpleNamespace(
            service=SimpleNamespace(address=("::1", 0)),
            peer_info={"Services": self.services},
        ))

    async def test_dim_holds_and_releases_only_brightness_down(self):
        send = AsyncMock()
        with patch.object(usb, "IndigoHIDService") as factory, patch.object(asyncio, "sleep") as sleep:
            factory.SERVICE_NAME = self.service_name
            service = factory.return_value.__aenter__.return_value
            await self.mirror.dim_display(send, 3)

        self.assertEqual(service.send_button.await_args_list, [
            call(0x0C, 0x70, usb.HID_BUTTON_STATE_DOWN),
            call(0x0C, 0x70, usb.HID_BUTTON_STATE_UP),
        ])
        sleep.assert_awaited_once_with(usb.DIM_HOLD_SECONDS)
        send.assert_not_awaited()

    async def test_cancelling_a_held_key_releases_it(self):
        service = AsyncMock()
        with patch.object(asyncio, "sleep", side_effect=asyncio.CancelledError):
            with self.assertRaises(asyncio.CancelledError):
                await usb.press_consumer_button(service, 0x70, usb.DIM_HOLD_SECONDS)
        service.send_button.assert_awaited_with(0x0C, 0x70, usb.HID_BUTTON_STATE_UP)

    async def test_unavailable_dimming_reports_a_session_warning(self):
        send = AsyncMock()
        self.services.clear()
        await self.mirror.dim_display(send, 3)
        self.assertEqual(send.await_args.args, ("error",))
        self.assertEqual(send.await_args.kwargs["session"], 3)
        self.assertEqual(send.await_args.kwargs["stage"], "session_option")
        self.assertEqual(send.await_args.kwargs["code"], "dim_failed")

    async def test_video_flows_while_dimming_and_only_starts_it_once(self):
        stream = self.mirror.stream
        for name in (
            "_resolve_display", "_ensure_fresh_stream", "_display_monitor_loop",
            "_decoder_refresh_loop", "_stall_watchdog",
        ):
            setattr(stream, name, AsyncMock())
        self.mirror.ensure_hid = AsyncMock()
        dim_started = asyncio.Event()

        async def dim(*_args):
            dim_started.set()
            await asyncio.Future()

        self.mirror.dim_display = AsyncMock(side_effect=dim)
        for sequence in range(3):
            packet = b"\0\0\0\0\0\0\0\0\1\x40"
            unit = (packet, sequence, 0, "hev1", 0, (1284, 2778), ())
            asyncio.Queue.put_nowait(self.mirror.queue, unit)

        live = AsyncMock()
        frames = []
        video_flows = asyncio.Event()

        async def send(kind, *_args, **fields):
            if kind == "video":
                frames.append(fields["rtp_timestamp"])
                if len(frames) == 3:
                    video_flows.set()

        task = asyncio.create_task(self.mirror.video(send, 3, live, dim_on_connect=True))
        try:
            await asyncio.wait_for(dim_started.wait(), 1)
            await asyncio.wait_for(video_flows.wait(), 1)
        finally:
            task.cancel()
            with self.assertRaises(asyncio.CancelledError):
                await task

        self.assertEqual(frames, [0, 1, 2])
        live.assert_awaited_once_with("hev1")
        self.mirror.dim_display.assert_awaited_once_with(send, 3)

    async def test_start_defaults_off_and_rejects_non_boolean(self):
        backend = usb.UsbBackend(AsyncMock())
        backend.connected.add("usb")
        backend.run_session = AsyncMock()
        self.addAsyncCleanup(backend.stop)
        header = {"type": "start", "session": 3, "device": "usb"}

        await backend.command(header)
        task = backend.session
        await task
        backend.run_session.assert_awaited_once_with("usb", 3, False)

        with self.assertRaises(ValueError):
            await backend.command({**header, "dim_on_connect": "false"})
        self.assertIs(backend.session, task)

        await backend.command({**header, "dim_on_connect": True})
        await backend.session
        self.assertEqual(backend.run_session.await_args, call("usb", 3, True))

    async def test_usb_reconnect_keeps_the_session_dim_option(self):
        waiting = asyncio.Event()

        async def send(kind, **fields):
            if kind == "state" and fields["state"] == "waiting_usb":
                waiting.set()

        attempts = asyncio.Queue()

        async def mirror_once(serial, _status, _live, session, dim_on_connect):
            await attempts.put((serial, session, dim_on_connect))
            await asyncio.Future()

        backend = usb.UsbBackend(send)
        backend.connected.add("usb")
        backend.mirror_once = mirror_once
        self.addAsyncCleanup(backend.stop)
        await backend.command({"type": "start", "session": 3, "device": "usb", "dim_on_connect": True})
        self.assertEqual(await asyncio.wait_for(attempts.get(), 1), ("usb", 3, True))

        backend.connected.clear()
        backend.usb_changed.set()
        await asyncio.wait_for(waiting.wait(), 1)
        backend.connected.add("usb")
        backend.usb_changed.set()
        self.assertEqual(await asyncio.wait_for(attempts.get(), 1), ("usb", 3, True))
