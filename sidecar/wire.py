"""Wireglass framing, shared by the USB backend and headless checks."""

import json
import struct

VERSION = 1
MAX_HEADER = 64 * 1024
MAX_PAYLOAD = 16 * 1024 * 1024
MAX_CLIPBOARD = 1024 * 1024


def read_exact(source, length):
    data = source.read(length)
    if len(data) != length:
        raise EOFError("truncated message")
    return data


def read_message(source, max_payload=MAX_PAYLOAD):
    first = source.read(1)
    if not first:
        return None
    header_size, payload_size = struct.unpack(">II", first + read_exact(source, 7))
    if not 1 <= header_size <= MAX_HEADER or payload_size > max_payload:
        raise ValueError("message exceeds framing limits")
    header = json.loads(read_exact(source, header_size))
    if not isinstance(header, dict) or type(header.get("v")) is not int or header["v"] != VERSION:
        raise ValueError("unsupported protocol version")
    return header, read_exact(source, payload_size)


def write_message(target, header, payload=b""):
    encoded = json.dumps(
        {"v": VERSION, **header}, ensure_ascii=False, allow_nan=False, separators=(",", ":")
    ).encode()
    target.write(struct.pack(">II", len(encoded), len(payload)))
    target.write(encoded)
    target.write(payload)
    target.flush()
