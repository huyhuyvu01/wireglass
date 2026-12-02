"""Check device-scoped USB workers without connected hardware."""

import asyncio
from pathlib import Path
import sys
from types import SimpleNamespace
import unittest
from unittest.mock import AsyncMock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "sidecar"))
import usb


class UsbSessionTest(unittest.IsolatedAsyncioTestCase):
    async def test_scoped_worker_waits_for_its_device_without_describing_other_devices(self):
        events = asyncio.Queue()
        connected = [SimpleNamespace(serial="ipad")]
        connecting = asyncio.Event()

        async def send(kind, **fields):
            await events.put((kind, fields))

        async def mirror_once(*_args):
            connecting.set()
            await asyncio.Future()

        backend = usb.UsbBackend(send, device="iphone")
        backend.mirror_once = AsyncMock(side_effect=mirror_once)
        self.addAsyncCleanup(backend.stop)
        with patch.object(usb, "usb_devices", side_effect=lambda: connected), \
             patch.object(usb, "describe", new_callable=AsyncMock) as describe:
            discovery = asyncio.create_task(backend.discover())
            try:
                with self.assertRaises(usb.SetupError):
                    await backend.command({"type": "start", "session": 1, "device": "ipad"})
                await backend.command({"type": "start", "session": 2, "device": "iphone"})
                self.assertEqual((await asyncio.wait_for(events.get(), 1))[1]["state"], "waiting_usb")
                backend.mirror_once.assert_not_awaited()
                connected.append(SimpleNamespace(serial="iphone"))
                await asyncio.wait_for(connecting.wait(), 2)
                self.assertEqual(backend.connected, {"iphone"})
                self.assertEqual((await asyncio.wait_for(events.get(), 1))[1]["state"], "connecting")
                self.assertTrue(events.empty())
                describe.assert_not_awaited()
            finally:
                discovery.cancel()
                await asyncio.gather(discovery, return_exceptions=True)
