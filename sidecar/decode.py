"""Separate, replaceable HEVC/H.264 worker. Never imports the USB backend."""

import collections
import fractions
import sys

import av
from PIL import Image

from wire import read_message, write_message

MAX_EDGE = 1600


def unpadded_extent(luma, extent, stride, cross_extent, cross_stride):
    # Scan only for thin padding so a wide black border stays intact. Ignore
    # a few nonblack samples on each line, which can appear during motion.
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
        if sum(value > 22 for value in samples) * 8 > len(samples):
            break
    else:
        return extent

    # Check just inside the boundary as well. A transition softened by the
    # encoder may not reach full contrast on the first nonblack line.
    if padding >= 3:
        for inset in range(padding, padding + 4):
            samples = edge_samples(inset)
            if sum(value >= 32 for value in samples) * 4 >= len(samples):
                return extent - padding
    return extent


def decoded_image(frame, metadata):
    width, height = frame.width, frame.height
    dw, dh = metadata["display_width"], metadata["display_height"]
    degrees = metadata["rotation"] % 360
    if dw and dh:
        if (width > height) != (dw > dh):
            dw, dh = dh, dw
            degrees = 0  # The stream already delivered upright frames.
        scale = min(1, width / dw, height / dh)
        # The encoder may pad to a macroblock at the right or bottom.
        crop_w, crop_h = round(dw * scale), round(dh * scale)
        if abs(width - crop_w) > width * 0.1 or abs(height - crop_h) > height * 0.1:
            crop_w, crop_h = width, height
    else:
        crop_w, crop_h = width, height

    if frame.format.name in ("yuv420p", "yuvj420p", "nv12"):
        # Encoder padding belongs to the source axes, even when it appears as a
        # top or left strip after rotation. Inspect luma before scaling or rotating.
        plane = frame.planes[0]
        luma = memoryview(plane)
        crop_w = min(crop_w, unpadded_extent(luma, width, 1, height, plane.line_size))
        crop_h = min(crop_h, unpadded_extent(luma, height, plane.line_size, width, 1))

    scale = min(1, MAX_EDGE / max(crop_w, crop_h))
    if crop_w == width and crop_h == height and degrees == 0:
        out_w, out_h = max(1, round(width * scale)), max(1, round(height * scale))
        plane = frame.reformat(width=out_w, height=out_h, format="bgra").planes[0]
        raw = bytes(plane)
        row = out_w * 4
        if plane.line_size != row:
            raw = b"".join(raw[i:i + row] for i in range(0, len(raw), plane.line_size))
        return out_w, out_h, degrees, raw

    out_w, out_h = max(1, round(crop_w * scale)), max(1, round(crop_h * scale))
    plane = frame.reformat(width=max(out_w, round(width * scale)),
                           height=max(out_h, round(height * scale)), format="rgba").planes[0]
    image = Image.frombytes("RGBA", (out_w, out_h), bytes(plane), "raw", "RGBA", plane.line_size, 1)
    if degrees:
        image = image.transpose({
            90: Image.Transpose.ROTATE_270,
            180: Image.Transpose.ROTATE_180,
            270: Image.Transpose.ROTATE_90,
        }[degrees])
    return *image.size, degrees, image.tobytes("raw", "BGRA")


def decode(source, target):
    decoder = None
    stream = None
    metadata = collections.OrderedDict()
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
                w, h, rotation, raw = decoded_image(frame, timed)
                # Fit to the reported display in its current orientation. The
                # encoded frame can change size while mirroring the same display.
                dw, dh = timed["display_width"], timed["display_height"]
                if not (dw and dh):
                    dw, dh = w, h
                elif timed["rotation"] % 180 == 90:
                    dw, dh = dh, dw
                write_message(target, {"type": "picture", "width": w, "height": h,
                                       "display_width": dw, "display_height": dh,
                                       "rotation": rotation, "received_us": timed["received_us"]}, raw)
        except av.error.InvalidDataError as exc:
            print(f"decoder dropped an invalid {header['codec']} access unit: {exc}", file=sys.stderr)
        write_message(target, {"type": "decoded"})


if __name__ == "__main__":
    decode(sys.stdin.buffer, sys.stdout.buffer)
