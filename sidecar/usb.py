"""USB-only backend for protocol v1. Private media hooks are pinned in requirements.txt."""

import asyncio
import contextlib
import logging
import time

from pymobiledevice3 import usbmux
from pymobiledevice3.exceptions import (
    AlreadyMountedError, ConnectionTerminatedError, NoDeviceConnectedError,
    NotPairedError, NotTrustedError, PairingError,
)
from pymobiledevice3.lockdown import create_using_usbmux
from pymobiledevice3.remote.core_device.device_info import DeviceInfoService
from pymobiledevice3.remote.core_device.display_service import DisplayService, is_media_in_use_error
from pymobiledevice3.remote.core_device.hid_service import (
    HID_BUTTON_STATE_CANCELED, HID_BUTTON_STATE_DOWN, HID_BUTTON_STATE_UP, IndigoHIDService,
    KEY_A, KEY_C, KEY_LBRACKET, KEY_LEFT_GUI, KEY_V,
    TOUCHSCREEN_STATE_CONTACT, TOUCHSCREEN_STATE_RELEASE, TouchscreenContact, UniversalHIDServiceService,
)
from pymobiledevice3.remote.core_device.orientation_service import OrientationService
from pymobiledevice3.remote.core_device.pasteboard_service import (
    POLICY_ALL_PROMISED, POLICY_PROMISE_SECONDARY, SET_REPLY_COMMAND,
    PasteboardService, _change_id, snapshot_text,
)
from pymobiledevice3.remote.core_device.screen_stream import ScreenStreamServer, _SubState
from pymobiledevice3.remote.tunnel_service import CoreDeviceTunnelProxy
from pymobiledevice3.remote.userspace_tunnel import TunnelProvider, UserspaceRsdTunnel
from pymobiledevice3.services.amfi import AmfiService
from pymobiledevice3.services.cryptexd import CryptexdService

from wire import MAX_CLIPBOARD

log = logging.getLogger(__name__)
REQUIRED_SERVICES = (
    DisplayService.SERVICE_NAME, UniversalHIDServiceService.SERVICE_NAME, DeviceInfoService.SERVICE_NAME,
)
TRUST = "Unlock the device, tap Trust This Computer, then enter the device passcode and retry."
DEVELOPER_MODE = (
    "On the device, open Settings → Privacy & Security → Developer Mode. "
    "Turn it on, restart, then confirm Turn On and enter the passcode. Retry when ready."
)
CONSUMER_PAGE = 0x0C
CONSUMER_MENU = 0x40
CONSUMER_POWER = 0x30
MIN_POWER_PRESS_SECONDS = 0.05
# Apple Accessory Design Guidelines, table 14-3.
BRIGHTNESS_DOWN = 0x70
DIM_HOLD_SECONDS = 4
HOME_DOUBLE_PRESS_GAP = 0.08
KEYBOARD_SHORTCUT_STEP_SECONDS = 0.05


class SetupError(Exception):
    def __init__(self, code, message):
        super().__init__(message)
        self.code = code


async def press_consumer_button(service, usage, hold=0.05):
    await service.send_button(CONSUMER_PAGE, usage, HID_BUTTON_STATE_DOWN)
    try:
        await asyncio.sleep(hold)
    finally:
        await service.send_button(CONSUMER_PAGE, usage, HID_BUTTON_STATE_UP)


def touch_point(values):
    if (not isinstance(values, (list, tuple)) or len(values) != 2
            or not all(type(value) is int and 0 <= value <= 65535 for value in values)):
        raise ValueError("touch coordinates must be a pair of unsigned 16-bit integers")
    return tuple(values)


def pinch_paths(fingers):
    if not isinstance(fingers, list) or len(fingers) != 2:
        raise ValueError("a pinch needs two finger paths")
    paths = []
    for path in fingers:
        if not isinstance(path, list) or len(path) != 2:
            raise ValueError("each finger path needs a start and end point")
        start, end = map(touch_point, path)
        paths.append((*start, *end))
    return paths


def keyboard_usages(usages):
    # The upstream virtual keyboard encodes usages below 240 in a bitmap.
    if (not isinstance(usages, list) or len(usages) > 236
            or not all(type(usage) is int and 4 <= usage < 240 for usage in usages)
            or len(set(usages)) != len(usages)):
        raise ValueError("keyboard usages must be distinct HID Keyboard usages from 4 to 239")
    return tuple(usages)


async def usb_devices():
    return await asyncio.wait_for(usbmux.select_devices_by_connection_type("USB"), 3)


async def describe(device):
    fallback = {"id": device.serial, "name": "Apple device", "transport": "usb"}
    try:
        async with asyncio.timeout(2):
            async with await create_using_usbmux(
                serial=device.serial, connection_type="USB", autopair=False
            ) as lockdown:
                values = lockdown.all_values
                product = values.get("ProductType", "")
                name = values.get("DeviceName") if lockdown.paired else None
                return {
                    **fallback, "name": name or ("iPad" if product.startswith("iPad") else "iPhone"),
                    "product": product, "os_version": lockdown.product_version,
                    "os_build": values.get("BuildVersion"), "trusted": lockdown.paired,
                }
    except Exception:
        log.debug("Could not read device details", exc_info=True)
        return fallback


class AccessUnits(asyncio.Queue):
    """Tag upstream's hvcC access units at enqueue time, before the next RTP packet."""

    def __init__(self, stream):
        super().__init__(maxsize=8)
        self.stream = stream

    def put_nowait(self, packet):
        stream = self.stream
        unit = (
            packet, stream._rtp_last_ts, time.monotonic_ns() // 1000,
            stream._codec_string, stream._display_rotation, stream._display_size,
            (stream._vps_nal, stream._sps_nal, stream._pps_nal),
        )
        if packet[4] in (3, 4, 5, 6) and self.full():
            # Geometry is also attached to each video frame.
            return
        super().put_nowait(unit)


def annex_b(data, parameters=()):
    start = b"\x00\x00\x00\x01"
    parts = [start + nal for nal in parameters if nal]
    while data:
        length = int.from_bytes(data[:4], "big")
        if not 0 < length <= len(data) - 4:
            raise ValueError("invalid hvcC NAL length")
        parts.append(start + data[4:4 + length])
        data = data[4 + length:]
    return b"".join(parts)


class Mirror:
    def __init__(self, rsd):
        self.rsd = rsd
        self.stream = ScreenStreamServer(rsd, audio_default_on=False)
        self.queue = AccessUnits(self.stream)
        self.stream._subscribers[self.queue] = _SubState()
        self.hid = None
        self.hid_stream = None
        self.service_id = None
        self.keyboard_id = None
        self.contact = None
        self.power_hold = None
        self.power_lock = asyncio.Lock()
        self.power_closed = False

    async def video(self, send, session, metalive, dim_on_connect=False):
        tasks = []
        try:
            async with asyncio.timeout(30):
                await self.stream._resolve_display()
                await self.stream._ensure_fresh_stream()
            for work in (
                self.stream._display_monitor_loop, self.stream._decoder_refresh_loop,
                self.stream._stall_watchdog,
            ):
                tasks.append(asyncio.create_task(work()))
            old_geometry = None
            ready = False
            deadline = asyncio.get_running_loop().time() + 15
            while True:
                if self.stream._device_disconnected.is_set():
                    raise ConnectionError("CoreDevice USB stream disconnected")
                if not ready and asyncio.get_running_loop().time() >= deadline:
                    raise SetupError("no_video", "The iPhone or iPad did not send a video keyframe. Unlock it and retry.")
                try:
                    unit = await asyncio.wait_for(self.queue.get(), timeout=1)
                except TimeoutError:
                    continue
                packet, rtp, received, codec, rotation, size, parameters = unit
                kind = packet[4]
                if kind not in (0, 1, 2) or codec is None:
                    continue
                keyframe = kind in (0, 2)
                if not ready:
                    if not keyframe:
                        continue
                    await self.ensure_hid()
                    await metalive(codec)
                    ready = True
                    if dim_on_connect:
                        tasks.append(asyncio.create_task(self.dim_display(send, session)))
                size = size or (0, 0)
                geometry = (rotation, *size)
                if geometry != old_geometry:
                    await send("rotation", session=session, degrees=rotation,
                               width=size[0], height=size[1])
                    old_geometry = geometry
                await send("video", annex_b(packet[5:], parameters if keyframe else ()),
                           session=session, codec="hevc", codec_profile=codec, format="annex_b",
                           keyframe=keyframe, rtp_timestamp=rtp,
                           received_us=received, rotation=rotation,
                           display_width=size[0], display_height=size[1])
        finally:
            self.stream._subscribers.clear()
            tasks.extend(self.stream._pli_tasks)
            for task in tasks:
                task.cancel()
            await asyncio.gather(*tasks, return_exceptions=True)

    async def ensure_hid(self):
        active_stream = self.stream._active_service
        if active_stream is None:
            raise SetupError("not_ready", "Wait for the live screen before sending input.")
        if self.hid_stream is active_stream:
            return
        async with asyncio.timeout(5):
            if self.hid is not None:
                old, self.hid = self.hid, None
                self.service_id = None
                keyboard_id, self.keyboard_id = self.keyboard_id, None
                self.contact = None
                if keyboard_id is not None:
                    with contextlib.suppress(Exception):
                        await asyncio.wait_for(old.send_keyboard(keyboard_id), timeout=0.2)
                await old.close()
            hid = UniversalHIDServiceService(self.rsd)
            try:
                await hid.connect()
                service_id = await hid.touchscreen_service_id(self.stream._display_unique_id)
            except BaseException:
                await hid.close()
                raise
            self.hid, self.service_id, self.hid_stream = hid, service_id, active_stream

    async def touch(self, phase, x, y):
        if self.service_id is None:
            raise SetupError("not_ready", "Wait for the live screen before sending touch input.")
        if phase not in ("down", "move", "up", "cancel"):
            raise ValueError("invalid touch phase")
        if phase == "down":
            await self.ensure_hid()
        if phase == "down" and self.contact:
            await self.touch("cancel", *self.contact[:2])
        if phase != "down" and self.contact is None:
            return
        started = self.contact[2] if self.contact else time.monotonic()
        release = phase in ("up", "cancel")
        if phase == "up":
            await asyncio.sleep(max(0, 0.05 - (time.monotonic() - started)))
        async with asyncio.timeout(3):
            await self.hid.send_touchscreen(
                TOUCHSCREEN_STATE_RELEASE if release else TOUCHSCREEN_STATE_CONTACT,
                x, y, service_id=self.service_id,
            )
        self.contact = None if release else (x, y, started)

    async def swipe(self, start, end):
        x1, y1 = start
        x2, y2 = end
        steps = 12
        await self.touch("down", x1, y1)
        try:
            for step in range(1, steps + 1):
                await asyncio.sleep(1 / 60)
                fraction = step / steps
                await self.touch("move", round(x1 + fraction * (x2 - x1)),
                                 round(y1 + fraction * (y2 - y1)))
            await self.touch("up", x2, y2)
        finally:
            if self.contact is not None:
                with contextlib.suppress(Exception):
                    await self.touch("cancel", *self.contact[:2])

    async def pinch(self, paths):
        if self.contact is not None:
            return
        await self.ensure_hid()
        hid, service_id = self.hid, self.service_id
        try:
            async with asyncio.timeout(0.5):
                await hid.multi_drag(paths, steps=6, duration=0.09, service_id=service_id)
        except BaseException:
            # The upstream gesture releases both fingers when it completes.
            # Release them here if a timeout or disconnect interrupted it.
            lifts = [TouchscreenContact(i, x, y, False) for i, (_, _, x, y) in enumerate(paths)]
            with contextlib.suppress(Exception):
                await asyncio.wait_for(hid.send_multitouch(lifts, service_id=service_id), timeout=0.2)
            raise

    async def press_home(self, app_switcher=False):
        action = "opening App Switcher" if app_switcher else "going Home"
        if self.service_id is None:
            raise SetupError("not_ready", f"Wait for the live screen before {action}.")
        if IndigoHIDService.SERVICE_NAME not in self.rsd.peer_info["Services"]:
            raise SetupError("home_unavailable", f"The device does not provide the Home control needed for {action}.")
        async with asyncio.timeout(5), IndigoHIDService(self.rsd) as service:
            # Consumer Menu is the Home action exposed by CoreDevice's button service.
            await press_consumer_button(service, CONSUMER_MENU)
            if app_switcher:
                await asyncio.sleep(HOME_DOUBLE_PRESS_GAP)
                await press_consumer_button(service, CONSUMER_MENU)

    async def power_button(self, phase):
        if phase not in ("press", "down", "up", "cancel"):
            raise ValueError("invalid power phase")
        async with self.power_lock, asyncio.timeout(5):
            if phase in ("up", "cancel"):
                await self.release_power(phase == "cancel")
                return
            if self.power_hold is not None or self.power_closed:
                return
            if IndigoHIDService.SERVICE_NAME not in self.rsd.peer_info["Services"]:
                raise SetupError("power_unavailable", "The device does not provide power button control.")
            service = IndigoHIDService(self.rsd)
            try:
                await service.connect()
                self.power_hold = (service, time.monotonic())
                await service.send_button(CONSUMER_PAGE, CONSUMER_POWER, HID_BUTTON_STATE_DOWN)
            except BaseException:
                with contextlib.suppress(Exception):
                    if self.power_hold is None:
                        await asyncio.wait_for(service.close(), timeout=0.5)
                    else:
                        await asyncio.wait_for(self.release_power(canceled=True), timeout=0.5)
                raise
            self.power_hold = (service, time.monotonic())
            if phase == "press":
                await self.release_power(canceled=False)

    async def release_power(self, canceled):
        hold, self.power_hold = self.power_hold, None
        if hold is None:
            return
        service, started = hold
        try:
            if not canceled:
                await asyncio.sleep(max(0, MIN_POWER_PRESS_SECONDS - (time.monotonic() - started)))
            state = HID_BUTTON_STATE_CANCELED if canceled else HID_BUTTON_STATE_UP
            await service.send_button(CONSUMER_PAGE, CONSUMER_POWER, state)
        except BaseException:
            if not canceled:
                with contextlib.suppress(Exception):
                    await asyncio.wait_for(
                        service.send_button(CONSUMER_PAGE, CONSUMER_POWER, HID_BUTTON_STATE_CANCELED),
                        timeout=0.5,
                    )
            raise
        finally:
            await service.close()

    async def ensure_keyboard(self):
        await self.ensure_hid()
        hid = self.hid
        if self.keyboard_id is None:
            self.keyboard_id = await hid.create_keyboard_service(product="Wireglass keyboard")
        return hid, self.keyboard_id

    async def keyboard(self, usages):
        async with asyncio.timeout(5):
            if usages:
                hid, keyboard_id = await self.ensure_keyboard()
                await hid.send_keyboard(keyboard_id, usages)
            elif self.keyboard_id is not None:
                await self.hid.send_keyboard(self.keyboard_id)

    async def key_shortcut(self, usage):
        async with asyncio.timeout(5):
            hid, keyboard_id = await self.ensure_keyboard()
            try:
                # iOS can interpret the key before Command if both arrive in one report.
                await hid.send_keyboard(keyboard_id, (KEY_LEFT_GUI,))
                await asyncio.sleep(KEYBOARD_SHORTCUT_STEP_SECONDS)
                await hid.send_keyboard(keyboard_id, (KEY_LEFT_GUI, usage))
                await asyncio.sleep(KEYBOARD_SHORTCUT_STEP_SECONDS)
                await hid.send_keyboard(keyboard_id, (KEY_LEFT_GUI,))
            finally:
                await hid.send_keyboard(keyboard_id)

    def pasteboard_service(self):
        if PasteboardService.SERVICE_NAME not in self.rsd.peer_info["Services"]:
            raise SetupError("clipboard_unavailable", "Device clipboard unavailable")
        return PasteboardService(self.rsd)

    async def read_clipboard(self, copy):
        async with asyncio.timeout(4), self.pasteboard_service() as service:
            if copy:
                before = _change_id(await service.get(data_policy=POLICY_ALL_PROMISED))
                await self.key_shortcut(KEY_C)
                for _ in range(8):
                    await asyncio.sleep(0.075)
                    reply = await service.get(data_policy=POLICY_PROMISE_SECONDARY)
                    after = _change_id(reply)
                    if after is not None and after != before:
                        break
                else:
                    raise SetupError("clipboard_no_copy", "No new device copy")
            else:
                reply = await service.get(data_policy=POLICY_PROMISE_SECONDARY)
            text = snapshot_text(reply)
            if not text:
                raise SetupError("clipboard_no_text", "No text in device clipboard")
            return text

    async def write_clipboard(self, text, paste):
        async with asyncio.timeout(4):
            async with self.pasteboard_service() as service:
                reply = await service.set_text(text)
                if reply.get("command") != SET_REPLY_COMMAND:
                    raise SetupError("clipboard_write_failed", "Device clipboard did not accept text")
            if paste:
                await self.key_shortcut(KEY_V)

    async def dim_display(self, send, session):
        service_available = IndigoHIDService.SERVICE_NAME in self.rsd.peer_info["Services"]
        if service_available:
            try:
                async with asyncio.timeout(6), IndigoHIDService(self.rsd) as service:
                    # iOS repeats a held brightness key and clamps at its minimum.
                    await press_consumer_button(service, BRIGHTNESS_DOWN, DIM_HOLD_SECONDS)
                return
            except Exception:
                log.debug("Could not send Brightness Down", exc_info=True)
        await send("error", session=session, stage="session_option", code="dim_failed",
                   message="Could not dim the device. Adjust brightness in its Control Center.")

    async def close(self):
        async def bounded(coro):
            with contextlib.suppress(Exception):
                await asyncio.wait_for(coro, timeout=2)

        self.power_closed = True
        with contextlib.suppress(Exception):
            await self.power_button("cancel")
        if self.hid is not None:
            if self.contact is not None:
                await bounded(self.touch("cancel", *self.contact[:2]))
            if self.keyboard_id is not None:
                await bounded(self.hid.send_keyboard(self.keyboard_id))
            await bounded(self.hid.close())
        if self.stream._active_service is not None:
            # Use the upstream shutdown API to release the device sharing indicator.
            await bounded(DisplayService.stop_all_streams(self.rsd))
        await bounded(self.stream._stop_active_stream())


async def open_usb_tunnel(serial, status):
    async def provider():
        lockdown = await create_using_usbmux(serial=serial, connection_type="USB", autopair=False)
        try:
            if not lockdown.paired:
                await status("trust_required", TRUST)
                try:
                    await lockdown.pair(timeout=0)
                    if not await lockdown.validate_pairing():
                        raise SetupError("trust_required", TRUST)
                except (PairingError, NotPairedError, NotTrustedError) as exc:
                    raise SetupError("trust_required", TRUST) from exc
            if lockdown.product_version.split(".")[0] != "27":
                raise SetupError("unsupported_os", f"Found {lockdown.product_version}. Wireglass requires iOS or iPadOS 27.x.")
            if not lockdown.all_values.get("ProductType", "").startswith(("iPhone", "iPad")):
                raise SetupError("unsupported_device", "Connect an iPhone or iPad to start mirroring.")
            if not await lockdown.get_developer_mode_status():
                with contextlib.suppress(Exception):
                    await AmfiService(lockdown).reveal_developer_mode_option_in_ui()
                raise SetupError("developer_mode_required", DEVELOPER_MODE)
            return TunnelProvider(await CoreDeviceTunnelProxy.create(lockdown), lockdown)
        except BaseException:
            await lockdown.close()
            raise

    return UserspaceRsdTunnel(provider_factory=provider, remotepairing_fallback=False)


def missing_services(rsd):
    return {name for name in REQUIRED_SERVICES if name not in rsd.peer_info["Services"]}


async def provision(rsd):
    mounter = CryptexdService(rsd)
    try:
        # Keep any existing image in place. The upstream installer can uninstall
        # a stale image when it finds a package without an active mount.
        if await mounter._installed_ddi() is not None:
            raise AlreadyMountedError("An Apple developer image is already installed.")
        await asyncio.wait_for(mounter.auto_install_ddi(), timeout=180)
    except Exception as exc:
        raise SetupError(
            "developer_image", f"Could not prepare the Apple developer image. {exc} See the setup instructions."
        ) from exc


class UsbBackend:
    def __init__(self, send, device=None):
        self.send = send
        self.device = device
        self.session = None
        self.session_id = None
        self.mirror = None
        self.connected = set()
        self.usb_changed = asyncio.Event()

    async def discover(self):
        last = None
        known = {}
        while True:
            service_error = None
            try:
                devices = await usb_devices()
            except (OSError, TimeoutError, usbmux.MuxException):
                devices = []
                service_error = "The Apple USB service is unavailable."
            connected = {device.serial for device in devices
                         if self.device is None or device.serial == self.device}
            if connected != self.connected:
                self.connected = connected
                self.usb_changed.set()
            if self.device is None:
                known = {key: value for key, value in known.items() if key in connected}
                for device in devices:
                    if device.serial not in known or not known[device.serial].get("trusted"):
                        known[device.serial] = await describe(device)
                visible = [known[key] for key in sorted(known)]
                if (visible, service_error) != last:
                    await self.send("devices", devices=visible, service_error=service_error)
                    last = (visible, service_error)
            await asyncio.sleep(1)

    async def stop(self):
        task, self.session = self.session, None
        self.session_id = None
        if task is not None:
            task.cancel()
            await asyncio.gather(task, return_exceptions=True)

    async def run_session(self, serial, session, dim_on_connect):
        async def state(value, message=None):
            await self.send("state", session=session, state=value, message=message)

        async def live(codec):
            await self.send("state", session=session, state="live", codec_profile=codec)

        async def wait_for_presence(present):
            while (serial in self.connected) != present:
                self.usb_changed.clear()
                await self.usb_changed.wait()

        try:
            while True:
                if serial not in self.connected:
                    await state("waiting_usb", "Reconnect the selected device over USB.")
                    await wait_for_presence(True)
                await state("connecting", "Opening the Apple USB tunnel.")
                disconnected = asyncio.create_task(wait_for_presence(False))
                current = asyncio.create_task(self.mirror_once(serial, state, live, session, dim_on_connect))
                try:
                    done, _ = await asyncio.wait(
                        (disconnected, current), return_when=asyncio.FIRST_COMPLETED
                    )
                    if disconnected not in done:
                        await current
                except (ConnectionError, ConnectionTerminatedError, NoDeviceConnectedError) as exc:
                    log.info("USB stream closed: %s", exc)
                    await state("waiting_usb", "The USB stream closed. Reconnecting when the device is available.")
                    await asyncio.sleep(2)
                finally:
                    for task in (disconnected, current):
                        if not task.done():
                            task.cancel()
                    await asyncio.gather(disconnected, current, return_exceptions=True)
        except asyncio.CancelledError:
            raise
        except SetupError as exc:
            await self.send("error", session=session, stage="setup", code=exc.code, message=str(exc))
        except Exception as exc:
            log.exception("USB session failed")
            code = "media_in_use" if is_media_in_use_error(exc) else "connection_failed"
            message = ("Close the Camera app and other device mirroring sessions, then retry."
                       if code == "media_in_use" else f"Could not mirror this device. {exc or type(exc).__name__}")
            await self.send("error", session=session, stage="setup", code=code, message=message)

    async def mirror_once(self, serial, status, live, session, dim_on_connect):
        for attempt in range(2):
            tunnel = await open_usb_tunnel(serial, status)
            try:
                rsd = await asyncio.wait_for(tunnel.aopen(), timeout=15)
                if missing_services(rsd):
                    if attempt:
                        raise SetupError("services_missing", "The developer image did not expose display and touch services.")
                    await status("preparing_image", "Preparing the Apple developer image. This can take a few minutes.")
                    await provision(rsd)
                    continue
                self.mirror = Mirror(rsd)
                try:
                    await self.mirror.video(self.send, session, live, dim_on_connect)
                finally:
                    mirror, self.mirror = self.mirror, None
                    await mirror.close()
            finally:
                await tunnel.aclose()

    async def command(self, header):
        op = header["type"]
        session = header["session"]
        if op == "start":
            serial = header["device"]
            if not isinstance(serial, str):
                raise ValueError("expected a USB device identifier")
            allowed = serial == self.device if self.device is not None else serial in self.connected
            if not allowed:
                raise SetupError("device_unavailable", "Select a connected USB device.")
            dim_on_connect = header.get("dim_on_connect", False)
            if type(dim_on_connect) is not bool:
                raise ValueError("dim_on_connect must be a boolean")
            await self.stop()
            self.session_id = session
            self.session = asyncio.create_task(self.run_session(serial, session, dim_on_connect))
        elif session != self.session_id:
            return
        elif op == "stop":
            await self.stop()
            await self.send("state", session=session, state="stopped")
        elif op in ("clipboard_read", "clipboard_write"):
            await self.transfer_clipboard(header)
        elif op == "power":
            if self.mirror is not None:
                await self.mirror.power_button(header["phase"])
            elif header["phase"] not in ("up", "cancel"):
                raise SetupError("not_ready", "Wait for the USB connection before using Power.")
        elif self.mirror is None:
            raise SetupError("not_ready", "Wait for the live screen before sending input.")
        elif op == "touch":
            await self.mirror.touch(header["phase"], *touch_point((header["x"], header["y"])))
        elif op == "swipe":
            await self.mirror.swipe(touch_point(header["start"]), touch_point(header["end"]))
        elif op == "pinch":
            await self.mirror.pinch(pinch_paths(header["fingers"]))
        elif op == "keyboard":
            await self.mirror.keyboard(keyboard_usages(header["usages"]))
        elif op == "select_all":
            await self.mirror.key_shortcut(KEY_A)
        elif op == "back":
            await self.mirror.key_shortcut(KEY_LBRACKET)
        elif op in ("home", "app_switcher"):
            await self.mirror.press_home(app_switcher=op == "app_switcher")
        elif op == "rotate":
            if header["direction"] not in ("left", "right"):
                raise ValueError("invalid rotation direction")
            async with asyncio.timeout(5):
                async with OrientationService(self.mirror.rsd) as service:
                    await service.rotate(header["direction"])

    async def transfer_clipboard(self, header):
        payload, error = b"", None
        try:
            if self.mirror is None:
                raise SetupError("not_ready", "Wait for the live screen")
            if header["type"] == "clipboard_read":
                text = await self.mirror.read_clipboard(header["copy"])
                encoded = text.encode("utf-8")
                if len(encoded) > MAX_CLIPBOARD:
                    raise SetupError("clipboard_too_large", "Device clipboard exceeds 1 MiB")
                payload = encoded
            else:
                await self.mirror.write_clipboard(header["text"], header["paste"])
        except SetupError as exc:
            error = str(exc)
        except TimeoutError:
            error = "Clipboard transfer timed out"
        except Exception:
            error = "Could not access device clipboard"
        await self.send("clipboard", payload, session=header["session"], request=header["request"], error=error)
