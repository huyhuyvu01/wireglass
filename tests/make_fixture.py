"""Generate the original, silent Wireglass HEVC test clip."""

from pathlib import Path

import av
from PIL import Image, ImageDraw

root = Path(__file__).resolve().parents[1]
with av.open(str(root / "fixtures/viewer.hevc"), "w", format="hevc") as out:
    stream = out.add_stream("libx265", 24)
    stream.width, stream.height, stream.pix_fmt = 320, 660, "yuv420p"
    stream.options = {
        "preset": "fast", "tune": "zerolatency",
        "x265-params": "log-level=error:pools=1:keyint=24:repeat-headers=1",
    }
    for step in range(72):
        image = Image.new("RGB", (320, 660), (21, 35, 40))
        draw = ImageDraw.Draw(image)
        draw.rounded_rectangle((25, 34, 295, 626), radius=24, fill=(31, 49, 55), outline=(64, 88, 92))
        draw.text((48, 59), "WIREGLASS", fill=(191, 242, 140), font_size=18)
        draw.text((48, 110), "Recorded", fill=(231, 241, 239), font_size=34)
        draw.text((48, 152), "test stream", fill=(231, 241, 239), font_size=34)
        for x in range(52, 279, 24):
            draw.line((x, 245, x, 538), fill=(47, 67, 70))
        for y in range(246, 565, 24):
            draw.line((50, y, 270, y), fill=(47, 67, 70))
        x = 65 + round(190 * (1 - abs(step / 36 - 1)))
        y = 275 + round(step * 3.1)
        draw.ellipse((x - 14, y - 14, x + 14, y + 14), fill=(191, 242, 140))
        draw.rounded_rectangle((48, 578, 272, 585), radius=3, fill=(64, 88, 92))
        draw.rounded_rectangle((48, 578, 50 + round(step * 222 / 71), 585), radius=3, fill=(191, 242, 140))
        for packet in stream.encode(av.VideoFrame.from_image(image)):
            out.mux(packet)
    for packet in stream.encode():
        out.mux(packet)
