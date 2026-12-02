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

    async def test_select_all_holds_command_before_pressing_a(self):
        hid = self.mirror.hid
        keyboard_id = 0x100002001
        hid.create_keyboard_service.return_value = keyboard_id
        await self.backend.command({"type": "select_all", "session": 1})
        self.assertEqual(hid.send_keyboard.await_args_list, [
            call(keyboard_id, (0xE3,)),
            call(keyboard_id, (0xE3, 0x04)),
            call(keyboard_id, (0xE3,)),
            call(keyboard_id),
        ])

    async def test_back_sends_command_left_bracket_without_touching_the_app(self):
        hid = self.mirror.hid
        keyboard_id = 0x100002001
        hid.create_keyboard_service.return_value = keyboard_id
        for _ in range(2):
            await self.backend.command({"type": "back", "session": 1})
        hid.create_keyboard_service.assert_awaited_once_with(product="Wireglass keyboard")
        self.assertEqual(hid.send_keyboard.await_args_list, [
            call(keyboard_id, (0xE3,)),
            call(keyboard_id, (0xE3, 0x2F)),
            call(keyboard_id, (0xE3,)),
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
            call(keyboard_id, (0xE3,)), call(keyboard_id, (0xE3, 0x2F)),
            call(keyboard_id, (0xE3,)), call(keyboard_id),
        ])

    async def test_invalid_keyboard_report_does_not_open_the_keyboard(self):
        for usages in ([True], [240], [4, 4], "4"):
            with self.assertRaises(ValueError):
                await self.backend.command({"type": "keyboard", "session": 1, "usages": usages})
        self.mirror.hid.create_keyboard_service.assert_not_awaited()

    async def test_copy_returns_only_the_new_device_clipboard(self):
        service_name = usb.PasteboardService.SERVICE_NAME
        self.mirror.rsd.peer_info["Services"][service_name] = {}
        text = "Điện thoại 📝\n"
        old = {"pasteboard": {"metadata": {"nonce": "n", "changeCount": 6}}}
        fresh = {"pasteboard": {
            "metadata": {"nonce": "n", "changeCount": 7},
            "items": [{"data": {"public.utf8-plain-text": {"data": text.encode()}}}],
        }}
        with (patch.object(usb, "PasteboardService") as factory,
              patch.object(self.mirror, "key_shortcut") as shortcut,
              patch.object(asyncio, "sleep")):
            factory.SERVICE_NAME = service_name
            service = factory.return_value.__aenter__.return_value
            service.get = AsyncMock(side_effect=[old, old, fresh])
            await self.backend.command({"type": "clipboard_read", "session": 1, "request": 7, "copy": True})
            shortcut.assert_awaited_once_with(usb.KEY_C)
            self.assertEqual(service.get.await_args_list, [
                call(data_policy=usb.POLICY_ALL_PROMISED),
                call(data_policy=usb.POLICY_PROMISE_SECONDARY),
                call(data_policy=usb.POLICY_PROMISE_SECONDARY),
            ])
            self.backend.send.assert_awaited_once_with("clipboard", text.encode(), session=1, request=7, error=None)
            service.get = AsyncMock(return_value=old)
            await self.backend.command({"type": "clipboard_read", "session": 1, "request": 8, "copy": True})
            self.backend.send.assert_awaited_with("clipboard", b"", session=1, request=8, error="No new device copy")

    async def test_paste_waits_until_the_device_accepts_the_text(self):
        service_name = usb.PasteboardService.SERVICE_NAME
        self.mirror.rsd.peer_info["Services"][service_name] = {}
        text = "clipboard\n📝"
        with patch.object(usb, "PasteboardService") as factory, patch.object(self.mirror, "key_shortcut") as shortcut:
            factory.SERVICE_NAME = service_name
            service = factory.return_value.__aenter__.return_value
            service.set_text = AsyncMock(return_value={"command": "SET_REPLY"})

            async def paste(usage):
                self.assertEqual(usage, usb.KEY_V)
                service.set_text.assert_awaited_once_with(text)

            shortcut.side_effect = paste
            header = {"type": "clipboard_write", "session": 1, "request": 9, "paste": True, "text": text}
            await self.backend.command(header)
            shortcut.assert_awaited_once_with(usb.KEY_V)
            self.backend.send.assert_awaited_once_with("clipboard", b"", session=1, request=9, error=None)
            service.set_text.return_value = {"command": "ERROR"}
            await self.backend.command({**header, "request": 10})
            shortcut.assert_awaited_once_with(usb.KEY_V)
            self.backend.send.assert_awaited_with(
                "clipboard", b"", session=1, request=10, error="Device clipboard did not accept text",
            )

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

    async def test_power_press_sends_one_short_button_press_without_video(self):
        self.mirror.stream._active_service = None
        self.mirror.service_id = None
        service_name = usb.IndigoHIDService.SERVICE_NAME
        with patch.object(usb, "IndigoHIDService") as factory, patch.object(asyncio, "sleep") as pause:
            factory.SERVICE_NAME = service_name
            service = factory.return_value = AsyncMock()
            await self.backend.command({"type": "power", "session": 1, "phase": "press"})
            self.assertEqual(service.send_button.await_args_list, [
                call(0x0C, 0x30, usb.HID_BUTTON_STATE_DOWN),
                call(0x0C, 0x30, usb.HID_BUTTON_STATE_UP),
            ])
            self.assertGreater(pause.await_args.args[0], 0)
            service.close.assert_awaited_once()

    async def test_power_hold_stays_down_until_the_release_on_the_same_connection(self):
        service_name = usb.IndigoHIDService.SERVICE_NAME
        with patch.object(usb, "IndigoHIDService") as factory:
            factory.SERVICE_NAME = service_name
            service = factory.return_value = AsyncMock()
            command = {"type": "power", "session": 1, "phase": "down"}
            await self.backend.command(command)
            await self.backend.command(command)
            service.send_button.assert_awaited_once_with(0x0C, 0x30, usb.HID_BUTTON_STATE_DOWN)
            service.close.assert_not_awaited()
            await self.backend.command({**command, "phase": "up"})
            await self.backend.command({**command, "phase": "up"})
            self.assertEqual(service.send_button.await_args_list, [
                call(0x0C, 0x30, usb.HID_BUTTON_STATE_DOWN),
                call(0x0C, 0x30, usb.HID_BUTTON_STATE_UP),
            ])
            service.close.assert_awaited_once()

    async def test_closing_mirror_cancels_a_held_power_button(self):
        self.mirror.stream._active_service = None
        service_name = usb.IndigoHIDService.SERVICE_NAME
        with patch.object(usb, "IndigoHIDService") as factory:
            factory.SERVICE_NAME = service_name
            service = factory.return_value = AsyncMock()
            await self.backend.command({"type": "power", "session": 1, "phase": "down"})
            await self.mirror.close()
            self.assertEqual(service.send_button.await_args_list, [
                call(0x0C, 0x30, usb.HID_BUTTON_STATE_DOWN),
                call(0x0C, 0x30, usb.HID_BUTTON_STATE_CANCELED),
            ])
            service.close.assert_awaited_once()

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
