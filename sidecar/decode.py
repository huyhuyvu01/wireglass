"""Separate, replaceable HEVC/H.264 worker. Never imports the USB backend."""

import collections
import fractions
import sys

import av
from PIL import Image

from wire import read_message, write_message

MAX_EDGE = 1600


def edge_padding(luma, extent, stride, cross_extent, cross_stride):
    # Wide black borders and dark scenes give no reliable padding measurement.
    # Ignore isolated bright samples caused by motion and compression.
    limit = extent // 32
    margin = cross_extent // 8
    start = margin * cross_stride
    stop = (cross_extent - margin) * cross_stride
    step = max(1, (cross_extent - 2 * margin) // 48) * cross_stride

    def edge_samples(padding):
        edge = (extent - 1 - padding) * stride
        return luma[edge + start:edge + stop:step]

    for padding in range(limit + 1):
        samples = edge_samples(padding)
        if sum(value > 22 for value in samples) * 4 > len(samples):
            break
    else:
        return None

    if padding < 3:
        return 0 if sum(value >= 32 for value in samples) * 2 >= len(samples) else None

    # Check just inside the boundary as well. A transition softened by the
    # encoder may not reach full contrast on the first nonblack line.
    for inset in range(padding, padding + 4):
        samples = edge_samples(inset)
        if sum(value >= 32 for value in samples) * 4 >= len(samples):
            return padding
    return None


def decoded_image(frame, display, rotation, landscape_padding):
    width, height = frame.width, frame.height
    dw, dh = display
    landscape = dw > dh > 0
    degrees = rotation
    if dw and dh:
        if degrees % 180 == 90 and dw != dh and (width > height) == landscape:
            degrees = 0  # The stream already delivered upright frames.
        if degrees % 180 == 90:
            dw, dh = dh, dw  # Measure padding in the source axes.
        scale = min(1, width / dw, height / dh)
        # The encoder may pad to a macroblock at the right or bottom.
        crop_w, crop_h = round(dw * scale), round(dh * scale)
        if abs(width - crop_w) > width * 0.1 or abs(height - crop_h) > height * 0.1:
            crop_w, crop_h = width, height
    else:
        crop_w, crop_h = width, height

    # In portrait, dark feed margins can look like padding as content scrolls.
    # Keep the geometry-based crop above. Only landscape needs the extra trim.
    if landscape and frame.format.name in ("yuv420p", "yuvj420p", "nv12"):
        # Encoder padding belongs to the source axes, even when it appears as a
        # top or left strip after rotation. Inspect luma before scaling or rotating.
        plane = frame.planes[0]
        luma = memoryview(plane)
        padding = (
            edge_padding(luma, width, 1, height, plane.line_size),
            edge_padding(luma, height, plane.line_size, width, 1),
        )
        geometry = (width, height, display, rotation)
        previous = landscape_padding.get(geometry, (0, 0))
        # Keep the last reliable crop during dark scenes. Hold the wider
        # crop when the detected boundary shifts by only a pixel or two.
        padding = tuple(
            old if new is None or 0 < new < old <= new + 2 else new
            for old, new in zip(previous, padding)
        )
        landscape_padding[geometry] = padding
        landscape_padding.move_to_end(geometry)
        if len(landscape_padding) > 8:
            landscape_padding.popitem(last=False)
        crop_w = min(crop_w, width - padding[0])
        crop_h = min(crop_h, height - padding[1])

    # Keep one output size per display even when the encoder changes resolution.
    output_w, output_h = (dw, dh) if dw and dh else (crop_w, crop_h)
    scale = min(1, MAX_EDGE / max(output_w, output_h))
    out_w, out_h = max(1, round(output_w * scale)), max(1, round(output_h * scale))

    if crop_w == width and crop_h == height and degrees == 0:
        plane = frame.reformat(width=out_w, height=out_h, format="bgra").planes[0]
        raw = bytes(plane)
        row = out_w * 4
        if plane.line_size != row:
            raw = b"".join(raw[i:i + row] for i in range(0, len(raw), plane.line_size))
        return out_w, out_h, raw

    plane = frame.reformat(width=round(width * out_w / crop_w),
                           height=round(height * out_h / crop_h), format="rgba").planes[0]
    image = Image.frombytes("RGBA", (out_w, out_h), bytes(plane), "raw", "RGBA", plane.line_size, 1)
    if degrees:
        image = image.transpose({
            90: Image.Transpose.ROTATE_270,
            180: Image.Transpose.ROTATE_180,
            270: Image.Transpose.ROTATE_90,
        }[degrees])
    return *image.size, image.tobytes("raw", "BGRA")


def decode(source, target):
    decoder = None
    stream = None
    metadata = collections.OrderedDict()
    landscape_padding = collections.OrderedDict()
    sequence = 0
    while message := read_message(source):
        header, payload = message
        key = (header["session"], header["codec"], header["epoch"])
        if key != stream:
            if header["codec"] not in ("hevc", "h264"):
                raise ValueError(f"unsupported codec {header['codec']}")
            decoder = av.CodecContext.create(header["codec"], "r")
            decoder.thread_count = 2
            decoder.thread_type = "SLICE"
            # Apple HEVC can advertise reorder delay despite sending low-delay
            # pictures. Output the first static frame immediately.
            decoder.flags |= av.codec.context.Flags.low_delay
            stream = key
            metadata.clear()
            landscape_padding.clear()
        sequence += 1
        packet = av.Packet(payload)
        packet.pts = sequence
        packet.time_base = fractions.Fraction(1, 1_000_000)
        metadata[sequence] = header
        if len(metadata) > 64:
            metadata.popitem(last=False)
        try:
            for frame in decoder.decode(packet):
                timed = metadata.pop(frame.pts, header)
                # Fit to the reported display in its current orientation. The
                # encoded frame can change size while mirroring the same display.
                dw, dh = timed["display_width"], timed["display_height"]
                rotation = timed["rotation"] % 360
                if rotation % 180 == 90:
                    dw, dh = dh, dw
                w, h, raw = decoded_image(frame, (dw, dh), rotation, landscape_padding)
                if not (dw and dh):
                    dw, dh = w, h
                write_message(target, {"type": "picture", "width": w, "height": h,
                                       "display_width": dw, "display_height": dh,
                                       "rotation": rotation, "received_us": timed["received_us"]}, raw)
        except av.error.InvalidDataError as exc:
            print(f"decoder dropped an invalid {header['codec']} access unit: {exc}", file=sys.stderr)
        write_message(target, {"type": "decoded"})


if __name__ == "__main__":
    decode(sys.stdin.buffer, sys.stdout.buffer)
