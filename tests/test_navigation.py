"""Check navigation and touch command delivery without a connected device."""

import asyncio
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

    async def test_app_switcher_holds_at_the_center_before_releasing(self):
        reports = self.mirror.hid.send_touchscreen.await_args_list

        async def sleep(seconds):
            if seconds == usb.APP_SWITCHER_HOLD_SECONDS:
                self.assertEqual(len(reports), 13)
                self.assertEqual(reports[-1], call(
                    usb.TOUCHSCREEN_STATE_CONTACT, 32768, 32768, service_id=257,
                ))

        with patch.object(asyncio, "sleep", side_effect=sleep) as pause:
            await self.backend.command({
                "type": "app_switcher", "session": 1, "start": [197, 32768], "end": [32768, 32768],
            })

        self.assertIn(call(usb.APP_SWITCHER_HOLD_SECONDS), pause.await_args_list)
        self.assertEqual(reports[0], call(usb.TOUCHSCREEN_STATE_CONTACT, 197, 32768, service_id=257))
        self.assertEqual(reports[-2], call(usb.TOUCHSCREEN_STATE_CONTACT, 32768, 32768, service_id=257))
        self.assertEqual(reports[-1], call(usb.TOUCHSCREEN_STATE_RELEASE, 32768, 32768, service_id=257))
        self.assertIsNone(self.mirror.contact)

    async def test_cancelling_app_switcher_during_the_hold_releases_contact(self):
        async def sleep(seconds):
            if seconds == usb.APP_SWITCHER_HOLD_SECONDS:
                raise asyncio.CancelledError

        with patch.object(asyncio, "sleep", side_effect=sleep):
            with self.assertRaises(asyncio.CancelledError):
                await self.backend.command({
                    "type": "app_switcher", "session": 1, "start": [32768, 65338], "end": [32768, 32768],
                })

        self.mirror.hid.send_touchscreen.assert_awaited_with(
            usb.TOUCHSCREEN_STATE_RELEASE, 32768, 32768, service_id=257,
        )
        self.assertIsNone(self.mirror.contact)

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

    async def test_pinch_moves_two_fingers_and_releases_both(self):
        hid = self.mirror.hid
        hid.multi_drag.side_effect = usb.UniversalHIDServiceService.multi_drag.__get__(hid)
        await self.backend.command({
            "type": "pinch", "session": 1,
            "fingers": [[[26000, 32000], [22000, 32000]], [[39000, 32000], [43000, 32000]]],
        })
        reports = [report.args[0] for report in hid.send_multitouch.await_args_list]
        self.assertEqual(len(reports), 8)
        self.assertEqual(reports[0], [usb.TouchscreenContact(0, 26000, 32000),
                                      usb.TouchscreenContact(1, 39000, 32000)])
        self.assertEqual(reports[-1], [usb.TouchscreenContact(0, 22000, 32000, False),
                                       usb.TouchscreenContact(1, 43000, 32000, False)])
        gaps = [right.x - left.x for left, right in reports[:-1]]
        self.assertEqual(gaps, sorted(gaps))
        self.assertTrue(all(left.touching and right.touching for left, right in reports[:-1]))

    async def test_interrupted_pinch_attempts_to_release_both_fingers(self):
        hid = self.mirror.hid
        hid.multi_drag.side_effect = ConnectionError("gesture interrupted")
        with self.assertRaises(ConnectionError):
            await self.backend.command({
                "type": "pinch", "session": 1,
                "fingers": [[[26000, 32000], [22000, 32000]], [[39000, 32000], [43000, 32000]]],
            })
        hid.send_multitouch.assert_awaited_once_with([
            usb.TouchscreenContact(0, 22000, 32000, False),
            usb.TouchscreenContact(1, 43000, 32000, False),
        ], service_id=257)
