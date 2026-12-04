# Stdio protocol v1

Rust writes commands to the Python backend's stdin and reads events from its stdout. Diagnostics go to stderr. See [protocol.rs](src/protocol.rs) for message fields and [wire.py](sidecar/wire.py) for Python framing.

```text
[u32 header length][u32 payload length][UTF-8 JSON header][binary payload]
```

Lengths are big-endian. Headers contain `v: 1` and a snake_case `type`. Limits are 64 KiB for headers and 16 MiB for payloads. EOF between messages closes the connection. Truncation or an unknown version is an error.

- The backend sends `hello` first. Discovery sends full `devices` snapshots. Device-scoped workers report session events without snapshots.
- `start` replaces the worker's current session. The client chooses a nonzero session ID and a device ID. `stop` ends the session and its reconnect attempts. Every `connecting` starts a new decoder epoch, including reconnects with the same session ID.
- Touch coordinates are 0–65535 in unrotated display space. Keyboard reports contain the complete set of held HID usages. An empty report releases all keys.
- `video` carries one Annex B access unit with rotation and native display dimensions. HEVC keyframes include VPS, SPS and PPS. RTP timestamps wrap at 32 bits. Arrival time is monotonic microseconds.
- Clipboard payloads are UTF-8 text up to 1 MiB. Replies match the command's request ID. Successful reads carry text. Writes and errors return empty payloads.
- The separate decoder takes compressed frames and returns BGRA pixels with display geometry. Decoded dimensions can differ from the display dimensions used for layout and touch.
