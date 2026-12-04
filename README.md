# Wireglass

Wireglass is a desktop app for USB mirroring and control of trusted iPhones and iPads running iOS or iPadOS 27.x.

**Source preview.** Live mirroring and control were verified on Ubuntu 24.04 with an iPhone 14 Plus running iOS 27.0.1. Windows is experimental. A native Windows build, Windows USB behavior, iPad hardware, and first-time pairing and developer image setup still need verification. See the [hardware results](HARDWARE.md).

## Using Wireglass

Click **Connect** beside a device to open a frameless mirror, then click or drag directly on its screen. Each device has its own window. **Show Window** brings its mirror forward. The mirror follows device rotation and fits the screen as the window is resized. Click **Rotate** to turn right or right-click it to turn left. The foreground app determines which orientations it supports. If a cable is unplugged, that mirror keeps a blurred copy of its last frame and resumes in the same window when the device returns.

Start a short upward drag at or just below the bottom of the mirrored screen to go Home. **Back** sends Command+[ to apps that handle that shortcut. You can also right-click the mirrored screen or drag right from just outside the left edge. For other apps, click their own Back control in the mirror. **App Switcher** opens the system app cards in either orientation. With the mirror focused, **Ctrl+Shift+B** triggers Back, **Ctrl+Shift+H** sends Home, **Ctrl+Shift+M** opens App Switcher, and **Ctrl+Shift+F** swipes from the right edge for apps that support Forward. Use **Ctrl+Shift+Left** or **Right** to rotate and **Ctrl+Shift+D** to disconnect.

Click the mirrored screen and type to send keys to the device. Wireglass uses US keyboard mappings and forwards modifier keys, arrows, and held keys. Super or Windows maps to Command, and Alt maps to Option. Press **F6** to switch keyboard focus between the device and Wireglass. When Wireglass has focus, **Tab** moves through its controls. Opening Settings or leaving the mirror window releases held keys.

With the mirror focused, **Ctrl+A** selects all text in the focused field. **Ctrl+C** copies selected text from the device to the PC, and **Ctrl+V** pastes PC clipboard text into the focused device field. If you already used **Copy** on the device, press **Ctrl+Shift+C** to bring that text to the PC. **Ctrl+Shift+V** prepares the device clipboard for pasting with its onscreen menu. Transfers support plain text up to 1 MiB.

In **Settings**, enable **Mouse wheel zoom** to send two-finger gestures over the mirrored screen. Scroll up to zoom in and down to zoom out in games and apps that support pinch gestures. The setting starts off and saves across launches.

Enable **Dim on connect** in **Settings** to lower the device screen to minimum brightness when a USB mirror goes live. It starts off, saves across launches, and applies to the next session you start and its automatic USB reconnects. Wireglass holds the device's Brightness Down key for four seconds without locking it. You can raise brightness again in the device's Control Center.

Click **Power** in the mirror toolbar to send a short side-button press. Press and hold it for the device's native long-press action, then release it. Locking the device can pause video. Power presses require an active USB control connection.

## Ubuntu

Install Rust with rustup, Python 3.12, the host USB service and the GPUI build dependencies. Run these commands from the repository root.

```sh
sudo apt install build-essential git pkg-config python3-venv usbmuxd libfontconfig1-dev \
  libwayland-dev libxkbcommon-dev libxkbcommon-x11-dev libxcb1-dev libvulkan1 mesa-vulkan-drivers
python3 -m venv .venv
.venv/bin/python -m pip install -r requirements.txt
cargo build --locked
cargo run --locked
```

Run `./target/debug/wireglass --install-launcher` after building to add Wireglass and its icon to your desktop's application menu.

Plug in the device with a USB data cable and unlock it. On Ubuntu, attachment typically starts `usbmuxd`. If the device picker stays empty, check `lsusb -d 05ac:`, `systemctl status usbmuxd` and `test -S /var/run/usbmuxd`. The app and sidecar run as your normal user.

## Windows (experimental)

Install Rust with the MSVC toolchain, Git, Python 3.12 x64, and Visual Studio Build Tools with **Desktop development with C++** and a Windows SDK. For live USB mirroring, install Apple's Windows iTunes package, which supplies Apple Mobile Device Support and the Apple Mobile Device Service, then plug in the unlocked device. The sidecar uses the service's loopback USBMux endpoint. [Apple Windows installer](https://www.apple.com/itunes/download/win64) · [Upstream host setup](https://doronz88.github.io/pymobiledevice3/latest/installation/)

Run these commands from the repository root in PowerShell:

```powershell
rustup default stable-x86_64-pc-windows-msvc
py -3.12 -m venv .venv
.\.venv\Scripts\python.exe -m pip install -r requirements.txt
cargo build --locked
cargo run --locked
```

If the device picker stays empty, run `Get-Service 'Apple Mobile Device Service'` and check that Windows sees the iPhone or iPad over USB.

## Trust and Developer Mode

1. In Wireglass, click **Connect** or **Check Again** beside the device. If the iPhone or iPad asks **Trust This Computer?**, tap **Trust** and enter the passcode on the device. Click **Check Again** if Wireglass still shows the Trust step.
2. If prompted for Developer Mode, open **Settings → Privacy & Security → Developer Mode** on the device. Turn it on, restart, confirm **Turn On** and enter the passcode. Reconnect in Wireglass. [Apple Developer Mode instructions](https://developer.apple.com/documentation/xcode/enabling-developer-mode-on-a-device)
3. If the developer services are missing, Wireglass attempts Apple's personalized developer image installation through pymobiledevice3 and rediscovers the services. This step uses Internet access to download the image and obtain Apple's signing ticket. If an image is already present and the services are still missing, see the upstream DDI instructions before changing the installed image. [Upstream mirroring and DDI setup](https://doronz88.github.io/pymobiledevice3/latest/guides/screen-mirroring/)
4. If mirroring is blocked while the device camera or another mirroring session is active, close it and retry.

## Repeat the checks

The [CI workflow](.github/workflows/ci.yml) builds Wireglass and runs the Rust and Python tests on Ubuntu and Windows without a USB device. To run the checks locally and try the demo:

```sh
cargo fmt --check
cargo test --locked
.venv/bin/python -m unittest discover -s tests -v
cargo run --locked -- --demo --trace
```

On Windows, replace `.venv/bin/python` with `.\.venv\Scripts\python.exe`. The demo loops a prerecorded HEVC clip through the same Rust framing reader, decoder worker and GPUI renderer. Resize the window and use the rotate buttons to exercise geometry. The USB discovery and decode smoke test is `.venv/bin/python tests/usb_probe.py`.

Windows and iPad test reports are welcome. Include the results of these checks in a GitHub issue. Remove device identifiers, device names, and private screen contents before sharing logs or screenshots.

For each new host or device:

- Record the host edition, version and architecture, device model, device OS/build, and observed codec. Run with `--trace` to see the negotiated profile and frame geometry.
- Check USB discovery and the on-device Trust and Developer Mode steps when a prompt is presented.
- Connect, confirm the picture updates, and resize the viewer.
- Tap a visible safe target and drag through a scrollable view. Rotate a landscape-capable app and repeat both actions.
- Unplug for at least five seconds, reconnect the same device, and verify video and touch return without restarting Wireglass.
- For **Dim on connect**, start with the device unlocked and its brightness slider above minimum. Enable the option, connect, and verify that the slider reaches minimum and that mirroring and touch still work. Raise the brightness and repeat with the option off to confirm that Wireglass leaves the slider alone.
- Disconnect explicitly and verify that the device's screen-sharing indicator clears.

## Implementation and distribution

GPUI is pinned to Zed revision `3ade1a5003156da47abd0452232c0842e2be4411`. Build with `--locked` to use the tested Cargo lockfile. The local Ubuntu run used Rust 1.100.1 and Python 3.12.3. The Rust app reads a [versioned stdio protocol](PROTOCOL.md), schedules decoding on a worker, and gives GPUI only the newest decoded frame. The worker uses PyAV and Pillow for decoding, scaling and rotating pixels.

The Python backend uses the host Apple USB service and pymobiledevice3's in-process CoreDeviceProxy tunnel. The home window runs discovery, and each mirror uses a device-scoped backend and decoder. The backend Python executable defaults to the repository's `.venv`. Set `WIREGLASS_PYTHON` to an alternate interpreter or `WIREGLASS_ROOT` to point a moved binary at the source directory containing `sidecar/` and `fixtures/`.

The prototype pins pymobiledevice3 because its media subscription hooks are internal to that package. Before shipping installers, review dependency notices and distribution terms, Python and decoder bundling, HEVC licensing, Apple driver and developer image distribution terms, and platform signing. [pymobiledevice3 licensing](https://github.com/doronz88/pymobiledevice3#license-and-credits)

## License

Wireglass is licensed under the [GNU General Public License, version 3 or later](LICENSE). Third-party fonts and symbols retain the licenses in [design/assets](design/assets). The photo credit is in the [design notes](design/README.md).
