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

    async def test_back_sends_command_left_bracket_without_touching_the_app(self):
        hid = self.mirror.hid
        keyboard_id = 0x100002001
        hid.create_keyboard_service.return_value = keyboard_id
        for _ in range(2):
            await self.backend.command({"type": "back", "session": 1})
        hid.create_keyboard_service.assert_awaited_once_with(product="Wireglass keyboard")
        self.assertEqual(hid.send_keyboard.await_args_list, [
            call(keyboard_id, (0xE3, 0x2F)),
            call(keyboard_id),
        ] * 2)
        hid.send_touchscreen.assert_not_awaited()

    async def test_keyboard_sends_complete_reports_and_reuses_the_back_keyboard(self):
        hid = self.mirror.hid
        keyboard_id = 0x100002001
        hid.create_keyboard_service.return_value = keyboard_id
        for usages in ([], [0x04, 0xE1], [0x04, 0x4F], []):
            await self.backend.command({"type": "keyboard", "session": 1, "usages": usages})
        await self.backend.command({"type": "back", "session": 1})
        hid.create_keyboard_service.assert_awaited_once_with(product="Wireglass keyboard")
        self.assertEqual(hid.send_keyboard.await_args_list, [
            call(keyboard_id, (0x04, 0xE1)), call(keyboard_id, (0x04, 0x4F)), call(keyboard_id),
            call(keyboard_id, (0xE3, 0x2F)), call(keyboard_id),
        ])

    async def test_invalid_keyboard_report_does_not_open_the_keyboard(self):
        for usages in ([True], [240], [4, 4], "4"):
            with self.assertRaises(ValueError):
                await self.backend.command({"type": "keyboard", "session": 1, "usages": usages})
        self.mirror.hid.create_keyboard_service.assert_not_awaited()

    async def test_app_switcher_double_presses_home_without_touching_the_app(self):
        service_name = usb.IndigoHIDService.SERVICE_NAME
        with patch.object(usb, "IndigoHIDService") as factory, patch.object(asyncio, "sleep") as sleep:
            factory.SERVICE_NAME = service_name
            service = factory.return_value.__aenter__.return_value
            service.send_button = AsyncMock()
            await self.backend.command({"type": "app_switcher", "session": 1})
            self.assertEqual(service.send_button.await_args_list, [
                call(0x0C, 0x40, usb.HID_BUTTON_STATE_DOWN),
                call(0x0C, 0x40, usb.HID_BUTTON_STATE_UP),
            ] * 2)
            self.assertEqual(sleep.await_args_list, [call(0.05), call(usb.HOME_DOUBLE_PRESS_GAP), call(0.05)])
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
