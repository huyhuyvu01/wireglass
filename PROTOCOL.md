# Wireglass stdio protocol v1

The parent sends commands to the backend's stdin. The backend sends events to stdout and writes diagnostics to stderr. Each message starts with two unsigned 32-bit big-endian lengths, followed by the specified number of bytes.

```text
[JSON header length][binary payload length][UTF-8 JSON header][binary payload]
```

Every header is an object with integer `v: 1` and a string `type`. The header limit is 64 KiB, and the payload limit is 16 MiB. Video events and clipboard transfers can carry payloads. Clipboard payloads are UTF-8 text up to 1 MiB. EOF between messages ends the connection. EOF within a message or an unknown version is a framing error.

## Commands

| Type | Fields and behavior |
| --- | --- |
| `start` | `session` is a nonzero unsigned 32-bit number chosen by the parent. `device` is an ID from the current device list or the worker's configured `--device` ID. Optional boolean `dim_on_connect` defaults to false and requests minimum device brightness at each live USB connection in this session. Replaces the previous session in the same worker. |
| `stop` | `session` stops the selected session and its reconnect attempts. |
| `touch` | `session`, `phase` (`down`, `move`, `up`, `cancel`), and integer `x` and `y` in 0…65535 in the unrotated frame's coordinate space. The app inverts the displayed rotation and maps only the fitted image rectangle. One contact is supported. |
| `swipe` | `session`, plus `start` and `end` coordinate pairs `[x, y]` in the same space as `touch`. Performs a paced single-contact swipe and releases it. The viewer uses this for the Forward shortcut. |
| `pinch` | `session` and `fingers` containing two paths, each `[[start_x, start_y], [end_x, end_y]]` in the same space as `touch`. Moves the two contacts together and releases both. |
| `keyboard` | `session` and `usages`, the complete set of currently held HID Keyboard usages (distinct integers from 4 to 239). An empty list releases every key. |
| `select_all` | `session`. Sends Command+A through the device's virtual keyboard. |
| `clipboard_read` | `session`, a positive `request` ID, and boolean `copy`. With `copy: true`, sends Command+C and waits for a new copy. With `copy: false`, reads the existing device clipboard. |
| `clipboard_write` | `session`, a positive `request` ID, boolean `paste` and a nonempty UTF-8 payload. Sets the device clipboard, then sends Command+V if `paste` is true. |
| `back` | `session`. Sends Command+[ through the device's virtual keyboard. The foreground app decides how to handle the shortcut. |
| `home` | `session`. Requests the system Home action through the device's button service. |
| `app_switcher` | `session`. Opens the system App Switcher via a double press through the device's Home control. |
| `power` | `session` and `phase` (`press`, `down`, `up`, or `cancel`). Sends a short Power press or holds the native button between `down` and `up`. `cancel` ends an interrupted hold. |
| `rotate` | `session`, `direction` (`left` or `right`). Requests a device rotation. Observe the resulting display updates to determine what was applied. |

## Events

| Type | Fields and behavior |
| --- | --- |
| `hello` | First event. `backend` identifies the implementation. |
| `devices` | A discovery worker sends the full `devices` snapshot and optional `service_error`. Each device has `id`, `name`, `transport` and optional `product`, `os_version`, `os_build`, `trusted`. Live transport is `usb`. A USB worker launched with `--device` monitors only that device and does not send snapshots. |
| `state` | `session`, `state`, optional `message` and `codec_profile`. States are `connecting`, `trust_required`, `developer_mode_required`, `preparing_image`, `live`, `waiting_usb`, `stopped`. A new `connecting` resets the decoder even if the session ID stayed the same after reconnect. |
| `rotation` | `session`, clockwise `degrees`, and native display `width` and `height`. An unknown dimension is zero. Emitted when geometry first becomes known or changes. |
| `video` | `session`, `codec` (`hevc` or `h264`), `codec_profile`, `format` (`annex_b`), `keyframe`, `rtp_timestamp`, `received_us`, `rotation`, `display_width`, `display_height`. Payload contains one compressed access unit. |
| `clipboard` | `session`, `request` and nullable `error`. A successful read carries UTF-8 text. A completed write or failed transfer has an empty payload. |
| `error` | Optional `session`, `stage` (`backend`, `protocol`, `setup`, `input`, `session_option`), machine-readable `code`, and actionable `message`. A `session_option` error leaves the live mirror and input running. |

`rtp_timestamp` is the source's unsigned wrapping 32-bit RTP timestamp. `received_us` is the backend's monotonic arrival clock in microseconds, with an arbitrary origin. Consumers should reset their timing baseline at each `connecting`. The prototype emits HEVC and puts VPS, SPS and PPS ahead of keyframes so the decoder can recover after a dropped access unit. The protocol can also carry H.264. Geometry on each access unit keeps pixels and input aligned even when rotation updates and video are processed asynchronously.

The USB backend can be replaced while keeping this interface. The separate private decode worker receives compressed access units from Rust and replies with decoded BGRA frames on its own pipes. Its replies carry the oriented display size separately from the decoded pixel dimensions so changes in encoder resolution leave the viewport and touch mapping stable.
