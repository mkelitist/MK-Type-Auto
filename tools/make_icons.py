#!/usr/bin/env python3
"""Generate the tray/exe icons: rounded-square tile with the letter م."""
from PIL import Image, ImageDraw, ImageFont

FONT = "assets/fonts/Vazirmatn-Bold.ttf"  # relative to project root

def make(color_a, color_b, path):
    S = 256
    img = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    # rounded tile with a vertical gradient
    grad = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    gd = ImageDraw.Draw(grad)
    for y in range(S):
        t = y / S
        r = int(color_a[0] + (color_b[0] - color_a[0]) * t)
        g = int(color_a[1] + (color_b[1] - color_a[1]) * t)
        b = int(color_a[2] + (color_b[2] - color_a[2]) * t)
        gd.line([(0, y), (S, y)], fill=(r, g, b, 255))
    mask = Image.new("L", (S, S), 0)
    md = ImageDraw.Draw(mask)
    md.rounded_rectangle([8, 8, S - 8, S - 8], radius=58, fill=255)
    img.paste(grad, (0, 0), mask)
    # the letter م
    try:
        font = ImageFont.truetype(FONT, 170)
    except OSError:
        font = ImageFont.load_default()
    bbox = d.textbbox((0, 0), "م", font=font)
    w, h = bbox[2] - bbox[0], bbox[3] - bbox[1]
    d.text(((S - w) / 2 - bbox[0], (S - h) / 2 - bbox[1] - 26), "م", font=font, fill=(255, 255, 255, 255))
    img.save(path, sizes=[(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)])
    print("wrote", path)

if __name__ == "__main__":
    make((124, 92, 252), (90, 63, 216), "assets/icon-on.ico")   # violet = active
    make((138, 143, 152), (104, 109, 118), "assets/icon-off.ico")  # gray = disabled
