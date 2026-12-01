"""Check Home and Back command delivery without a connected device."""

from pathlib import Path
import sys
from types import SimpleNamespace
import unittest
from unittest.mock import AsyncMock, call, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "sidecar"))
import usb


class NavigationTest(unittest.IsolatedAsyncioTestCase):
    def setUp(self):
        rsd = SimpleNamespace(
            service=SimpleNamespace(address=("::1", 0)),
            peer_info={"Services": {usb.IndigoHIDService.SERVICE_NAME: {}}},
        )
        self.mirror = usb.Mirror(rsd)
        self.mirror.stream._active_service = object()
        self.mirror.hid_stream = self.mirror.stream._active_service
        self.mirror.hid = AsyncMock()
        self.mirror.service_id = 257
        self.backend = usb.UsbBackend(AsyncMock())
        self.backend.session_id = 1
        self.backend.mirror = self.mirror

    async def test_swipe_sends_paced_contact_updates_then_releases(self):
        await self.backend.command({
            "type": "swipe", "session": 1, "start": [393, 32000], "end": [32768, 32000],
        })
        reports = self.mirror.hid.send_touchscreen.await_args_list
        self.assertEqual(len(reports), 14)
        self.assertEqual(reports[0], call(usb.TOUCHSCREEN_STATE_CONTACT, 393, 32000, service_id=257))
        self.assertEqual(reports[-1], call(usb.TOUCHSCREEN_STATE_RELEASE, 32768, 32000, service_id=257))
        self.assertTrue(all(report.args[0] == usb.TOUCHSCREEN_STATE_CONTACT for report in reports[:-1]))
        self.assertEqual(sorted(report.args[1] for report in reports), [report.args[1] for report in reports])
        self.assertIsNone(self.mirror.contact)

    async def test_bad_swipe_leaves_the_device_untouched(self):
        with self.assertRaises(ValueError):
            await self.backend.command({
                "type": "swipe", "session": 1, "start": [393, -1], "end": [32768, 32000],
            })
        self.mirror.hid.send_touchscreen.assert_not_awaited()

    async def test_home_presses_and_releases_the_system_button(self):
        service_name = usb.IndigoHIDService.SERVICE_NAME
        with patch.object(usb, "IndigoHIDService") as factory:
            factory.SERVICE_NAME = service_name
            service = AsyncMock()
            factory.return_value.__aenter__.return_value = service
            await self.backend.command({"type": "home", "session": 1})
            self.assertEqual(service.send_button.await_args_list, [
                call(0x0C, 0x40, usb.HID_BUTTON_STATE_DOWN),
                call(0x0C, 0x40, usb.HID_BUTTON_STATE_UP),
            ])
        self.mirror.hid.send_touchscreen.assert_not_awaited()
