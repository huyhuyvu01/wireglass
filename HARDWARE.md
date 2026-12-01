# Hardware verification

Run on December 1, 2026. The device was already trusted and Developer Mode was enabled. Apple display and touch services were present at the first connection, so first-time setup prompts and developer image installation were outside this hardware run.

| Host | Device | Codec | Result |
| --- | --- | --- | --- |
| Ubuntu 24.04.5 LTS, x86_64, kernel 7.0.0-43-generic, X11 | iPhone 14 Plus (`iPhone14,8`), iOS 27.0.1 (24A446) | HEVC Main, `hev1.1.6.L150.B0` | USB discovery, live mirroring, portrait tap and drag, rotation, landscape tap and drag, physical USB reconnect and touch after reconnect passed. |
| Ubuntu | iPad | Pending | Build ran on Ubuntu. iPad hardware checks pending. |
| Windows x64 | iPhone | Pending | Native Windows build and hardware checks pending. |
| Windows x64 | iPad | Pending | Native Windows build and hardware checks pending. |

## Ubuntu observations

- The host's `usbmuxd` (1.1.1-5~exp3ubuntu2.1) listed one USB device. Paired Lockdown identified the model, iOS version and build.
- The sidecar decoded the first live HEVC keyframe. Its touch request opened the Utilities folder. GPUI independently decoded, rendered, rotated and resized the prerecorded HEVC fixture.
- From the GPUI mirror, a click navigated back from Auto-Lock. A drag in Settings scrolled the list in portrait.
- With Safari physically rotated to landscape, the viewer changed from a 740 × 1600 decoded image to 1600 × 740. A viewer click focused Safari's address bar and a drag scrolled its Start Page. The viewer's Rotate Right button returned Safari to portrait.
- During a physical unplug and replug, the original window moved through `WaitingUsb → Connecting → Live` with the same app process and session ID. The resumed stream negotiated the same HEVC profile. A viewer click focused the address bar and brought up the iPhone keyboard after reconnect.
- Automated checks passed for Rust framing, input coordinate transforms, Python framing, prerecorded HEVC decode, protocol errors, and stopping and starting a session.

The pinned Python dependencies also resolved for Windows x64/Python 3.12.

The built app is in `target/debug/wireglass`. Device identifiers and phone screenshots are excluded from this record.

## Dim on connect

On Ubuntu 24.04.5 LTS with the same iPhone 14 Plus and iOS 27.0.1 (24A446), Wireglass rendered live HEVC Main (`hev1.1.6.L150.B0`) with the option off and on. The display's `IOMFBBrightnessLevel` stayed at 43,249,832 with the option off. With the option on, it fell to 471,859, the panel reading at iOS's zero logical brightness. The preference persisted after restarting the app.

The sidecar holds the Consumer HID Brightness Down key through pymobiledevice3's Indigo service. Automated checks cover releasing the key on cancellation, keeping video live during the request, and carrying the option across USB reconnects. The dimming change still needs Windows and iPad hardware verification. [Apple Accessory Design Guidelines, table 14-3](https://developer-rno.apple.com/accessories/Accessory-Design-Guidelines.pdf#page=94)

## Physical screen off during USB control

Read-only checks on the same iPhone used pymobiledevice3 11.67.2 and the mounted developer image 27.2.52.0 (27B52). CoreDevice reported the built-in panel's backlight state and advertised mirrored video, virtual external video, audio, and screenshots. Accessibility Audit returned nine setting identifiers, with no brightness or Screen Curtain control.

A static inspection of the 27B52 display daemon identified handlers for media support, start, stop, and status. The daemon references a private backlight entitlement and a local `disableDisplayWakeOnStart` preference. The latter skips a display wake when starting a stream. The investigation did not find a USB request to blank an active built-in panel while preserving normal touch control. REA image identity record `ev_da301a8c72127736b4413ff634d6b7d4dbaed08bd084a47328be34b165f70407` covers the DMG root. The handler observations come from a symbol and string inventory of the extracted ARM64e binaries.

Apple's iOS Screen Curtain requires VoiceOver, which changes how touch input works. Apple's locked-device iPhone Mirroring uses a separate wireless Continuity connection to a Mac. [Screen Curtain](https://support.apple.com/en-asia/111797) · [iPhone Mirroring requirements](https://support.apple.com/en-us/120421)
