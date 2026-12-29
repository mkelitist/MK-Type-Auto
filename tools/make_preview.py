#!/usr/bin/env python3
"""Render a faithful preview of the MK-Type-Auto popup using the exact same
theme colors / layout math as src/popup.rs (dark theme)."""
from PIL import Image, ImageDraw, ImageFont

W, H = 900, 640
S = 2  # supersample

def sd_rounded(px, py, x0, y0, x1, y1, r):
    cx = min(max(px, x0 + r), x1 - r)
    cy = min(max(py, y0 + r), y1 - r)
    return ((px - cx) ** 2 + (py - cy) ** 2) ** 0.5 - r

def mix(a, b, t):
    return tuple(int(a[i] + (b[i] - a[i]) * t) for i in range(3))

def render_popup(mode, title_word="سلا", items=None):
    """mode: 'sugg' | 'rec'"""
    shadow_m, radius, pad = 16, 12, 10
    item_h, footer_h, font_px = 46, 26, 16
    w_content = 360
    if mode == "sugg":
        h_content = pad * 2 + len(items) * item_h + footer_h + 1
    else:
        h_content = pad * 2 + 30 + 58 + 20
    w, h = w_content + shadow_m * 2, h_content + shadow_m * 2
    bg, band, border = (0x1E, 0x1F, 0x29), None, (0x2E, 0x30, 0x40)
    accent = (0x7C, 0x5C, 0xFC)
    band = mix(bg, accent, 0.18)
    text_c, sel_text, muted = (0xE9, 0xEA, 0xF2), (255, 255, 255), (0x8A, 0x8D, 0xA3)
    danger = (0xE4, 0x58, 0x6B)

    img = Image.new("RGBA", (w * S, h * S), (0, 0, 0, 0))
    px = img.load()
    sel = 0
    for y in range(h * S):
        for x in range(w * S):
            X, Y = x / S, y / S
            d = sd_rounded(X, Y, shadow_m, shadow_m, w - shadow_m, h - shadow_m, radius)
            cov = max(0.0, min(1.0, 0.5 - d))
            if cov > 0:
                c = bg
                if mode == "sugg":
                    by0 = shadow_m + pad + sel * item_h + pad // 2
                    by1 = by0 + item_h - pad
                    bd = sd_rounded(X, Y, shadow_m + pad // 2, by0, w - shadow_m - pad // 2, by1, radius * 0.66)
                    bcov = max(0.0, min(1.0, 0.5 - bd))
                    if bcov > 0:
                        c = mix(c, band, bcov)
                if d > -1.6:
                    t = max(0.0, min(1.0, 1.0 - abs(d) / 1.3))
                    c = mix(c, border, t * 0.9)
                a = int(cov * 255)
                px[x, y] = (*c, a)
            elif d < shadow_m:
                t = 1 - d / shadow_m
                a = int(120 * t * t)
                if a:
                    px[x, y] = (0, 0, 0, a)
    # separator
    if mode == "sugg":
        sy = (h - shadow_m - footer_h) * S
        for x in range((shadow_m + pad) * S, (w - shadow_m - pad) * S):
            a = px[x, int(sy)][3]
            px[x, int(sy)] = (*muted, a)
    draw = ImageDraw.Draw(img)
    try:
        f_reg = ImageFont.truetype("assets/fonts/Vazirmatn-Regular.ttf", font_px * S)
        f_bold = ImageFont.truetype("assets/fonts/Vazirmatn-Bold.ttf", font_px * S)
        f_small = ImageFont.truetype("assets/fonts/Vazirmatn-Regular.ttf", int(9.5 * S))
    except OSError:
        f_reg = f_bold = f_small = ImageFont.load_default()

    def right_text(s, x0, y0, x1, y1, font, fill):
        bbox = draw.textbbox((0, 0), s, font=font)
        tw = bbox[2] - bbox[0]
        th = bbox[3] - bbox[1]
        draw.text((x1 - tw - bbox[0], y0 + (y1 - y0 - th) / 2 - bbox[1]), s, font=font, fill=fill)

    if mode == "sugg":
        for i, word in enumerate(items):
            ry0, ry1 = (shadow_m + pad + i * item_h) * S, (shadow_m + pad + (i + 1) * item_h) * S
            right_text(word, (shadow_m + pad) * S, ry0, (w - shadow_m - pad) * S, ry1,
                       f_bold if i == sel else f_reg,
                       tuple(sel_text) if i == sel else text_c)
        fy0 = (h - shadow_m - footer_h) * S
        right_text("\u200F Tab تکمیل · ↑↓ جابه‌جایی · Esc بستن",
                   (shadow_m + pad) * S, fy0, (w - shadow_m - pad) * S, (h - shadow_m) * S,
                   f_small, tuple(muted))
    else:
        ry0, ry1 = shadow_m * S, (shadow_m + pad + 30) * S
        right_text("در حال ضبط گفتار…", (shadow_m + pad) * S, ry0,
                   (w - shadow_m - pad - 34) * S, ry1, f_bold, tuple(sel_text))
        body = "سلام این یک آزمایش برای تایپ با صدا"
        by0 = (shadow_m + pad + 34) * S
        right_text(body, (shadow_m + pad) * S, by0, (w - shadow_m - pad) * S, by0 + 58 * S, f_reg, tuple(text_c))
        # pulsing red dot
        cx, cy, r = (w - shadow_m - pad - 18) * S, (shadow_m + pad + 15) * S, 6 * S
        draw.ellipse([cx - r, cy - r, cx + r, cy + r], fill=(*danger, 255))
    return img

canvas = Image.new("RGBA", (W * S, H * S), (246, 247, 251, 255))
# a fake "text editor" backdrop
draw = ImageDraw.Draw(canvas)
draw.rectangle([0, 0, W * S, H * S], fill=(246, 247, 251, 255))
try:
    f_doc = ImageFont.truetype("assets/fonts/Vazirmatn-Regular.ttf", 22 * S)
except OSError:
    f_doc = ImageFont.load_default()
for i, line in enumerate(["سلام رفیق، امشب می‌خواهیم یک برنامهٔ جدید برای تایپ فا", "این متن در حال تایپ است و منوی پیشنهاد دقیقاً زیر", ""]):
    bbox = draw.textbbox((0, 0), line, font=f_doc)
    tw = bbox[2] - bbox[0]
    draw.text((W * S - 60 * S - tw, (40 + i * 44) * S), line, font=f_doc, fill=(40, 42, 55, 255))
draw.rectangle([(W * S - 60 * S - 620, (40 + 2 * 44) * S + 28 * S), (W * S - 60 * S - 620 + 2, (40 + 2 * 44) * S + 28 * S + 26 * S)], fill=(124, 92, 252, 255))

sugg = render_popup("sugg", items=["سلام", "سلام‌علیکم", "سلامی", "سالن", "سلامت"])
rec = render_popup("rec")
canvas.alpha_composite(sugg, (int((W - 380) * S), int((190) * S)))
canvas.alpha_composite(rec, (int((W - 560) * S), int((430) * S)))
canvas = canvas.resize((W, H), Image.LANCZOS)
canvas.save("docs/preview.png")
print("wrote docs/preview.png")
