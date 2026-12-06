#!/usr/bin/env python3
"""Draws the Ferma app icon: assets/icon/Ferma.icns and assets/icon/icon-1024.png.

    python3 -m venv /tmp/v && /tmp/v/bin/pip install pillow
    /tmp/v/bin/python scripts/icon.py

A rounded square on the macOS icon grid (824 of 1024, shadow below), a dark green
field, a prompt chevron and a cursor block; above them three tab dots in the
colours of agent statuses (working, waiting, finished). Sizes of 32 pixels and
less leave the dots out so the prompt stays readable.
"""
import os
import subprocess
import sys
import tempfile

from PIL import Image, ImageDraw, ImageFilter

SS = 4  # supersampling


def lerp(a, b, t):
    return tuple(int(a[i] + (b[i] - a[i]) * t) for i in range(len(a)))


def render(size, simple):
    n = 1024 * SS
    img = Image.new("RGBA", (n, n), (0, 0, 0, 0))
    inset, side = 100 * SS, 824 * SS
    radius = int(side * 0.2237)
    box = (inset, inset, inset + side, inset + side)

    # Shadow under the tile.
    shadow = Image.new("L", (n, n), 0)
    ImageDraw.Draw(shadow).rounded_rectangle(
        (box[0], box[1] + 12 * SS, box[2], box[3] + 12 * SS), radius=radius, fill=110
    )
    shadow = shadow.filter(ImageFilter.GaussianBlur(18 * SS))
    img.paste(Image.new("RGBA", (n, n), (0, 0, 0, 255)), (0, 0), shadow)

    # Field: a vertical gradient with a soft light from the top.
    field = Image.new("RGBA", (n, n))
    fd = ImageDraw.Draw(field)
    top, bottom = (34, 92, 78, 255), (12, 30, 28, 255)
    for y in range(box[1], box[3]):
        t = (y - box[1]) / side
        fd.line([(box[0], y), (box[2], y)], fill=lerp(top, bottom, t ** 0.9))
    glow = Image.new("L", (n, n), 0)
    ImageDraw.Draw(glow).ellipse((box[0] - side // 4, box[1] - side // 2, box[2] + side // 4, box[1] + side // 2), fill=70)
    glow = glow.filter(ImageFilter.GaussianBlur(120 * SS))
    field = Image.composite(Image.new("RGBA", (n, n), (90, 190, 150, 255)), field, glow)
    mask = Image.new("L", (n, n), 0)
    ImageDraw.Draw(mask).rounded_rectangle(box, radius=radius, fill=255)
    img.paste(field, (0, 0), mask)

    # Translucent details go on their own layer: drawing them straight onto the
    # image would replace the pixels under them instead of blending.
    overlay = Image.new("RGBA", (n, n), (0, 0, 0, 0))
    od = ImageDraw.Draw(overlay)
    # A thin inner edge, as on system icons.
    od.rounded_rectangle(box, radius=radius, outline=(255, 255, 255, 46), width=4 * SS)
    d = ImageDraw.Draw(img)

    s = SS
    if not simple:
        # Tab dots: working (blue), waiting (orange), finished (grey).
        y = 248 * s
        for i, col in enumerate([(97, 175, 239), (245, 166, 35), (150, 160, 158)]):
            x = 236 * s + i * 76 * s
            r = 26 * s
            d.ellipse((x - r, y - r, x + r, y + r), fill=col + (255,))
        od.line([(196 * s, 318 * s), (828 * s, 318 * s)], fill=(255, 255, 255, 34), width=5 * s)

    # The prompt chevron.
    cy = 560 * s if not simple else 512 * s
    w = 64 * s if not simple else 84 * s
    left, tip, half = 250 * s, 470 * s, 150 * s
    if simple:
        left, tip, half = 230 * s, 490 * s, 190 * s
    mint = (110, 231, 183, 255)
    d.line([(left, cy - half), (tip, cy), (left, cy + half)], fill=mint, width=w, joint="curve")
    for p in [(left, cy - half), (left, cy + half)]:
        d.ellipse((p[0] - w // 2, p[1] - w // 2, p[0] + w // 2, p[1] + w // 2), fill=mint)
    # The cursor block.
    cx0 = 548 * s if not simple else 580 * s
    ch = 70 * s if not simple else 96 * s
    d.rounded_rectangle((cx0, cy + half - ch // 2 - 6 * s, cx0 + 230 * s, cy + half + ch // 2 - 6 * s), radius=14 * s, fill=(236, 246, 242, 255))

    img = Image.alpha_composite(img, overlay)
    return img.resize((size, size), Image.LANCZOS)


def layer_images(root):
    """Layers for Icon Composer (assets/icon/Ferma.icon): the system draws the shape,
    the glass and the light; we give the field colour and two transparent layers on the
    full 1024 canvas — the tab dots with their line, and the prompt with the cursor."""
    n = 1024 * SS
    k = 1024 / 824  # the tile of the flat icon fills the whole canvas here

    def at(v, base=100):
        return int((v - base) * k * SS)

    tabs = Image.new("RGBA", (n, n), (0, 0, 0, 0))
    d = ImageDraw.Draw(tabs)
    y = at(248)
    for i, col in enumerate([(97, 175, 239), (245, 166, 35), (150, 160, 158)]):
        x, r = at(236 + i * 76), int(26 * k * SS)
        d.ellipse((x - r, y - r, x + r, y + r), fill=col + (255,))
    d.line([(at(196), at(318)), (at(828), at(318))], fill=(255, 255, 255, 90), width=int(5 * k * SS))

    prompt = Image.new("RGBA", (n, n), (0, 0, 0, 0))
    d = ImageDraw.Draw(prompt)
    cy, w = at(560), int(64 * k * SS)
    left, tip, half = at(250), at(470), int(150 * k * SS)
    mint = (110, 231, 183, 255)
    d.line([(left, cy - half), (tip, cy), (left, cy + half)], fill=mint, width=w, joint="curve")
    for p in [(left, cy - half), (left, cy + half)]:
        d.ellipse((p[0] - w // 2, p[1] - w // 2, p[0] + w // 2, p[1] + w // 2), fill=mint)
    ch = int(70 * k * SS)
    d.rounded_rectangle(
        (at(548), cy + half - ch // 2 - int(6 * k * SS), at(778), cy + half + ch // 2 - int(6 * k * SS)),
        radius=int(14 * k * SS),
        fill=(236, 246, 242, 255),
    )
    assets = os.path.join(root, "Ferma.icon", "Assets")
    os.makedirs(assets, exist_ok=True)
    tabs.resize((1024, 1024), Image.LANCZOS).save(os.path.join(assets, "tabs.png"))
    prompt.resize((1024, 1024), Image.LANCZOS).save(os.path.join(assets, "prompt.png"))


def main():
    root = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "assets", "icon")
    os.makedirs(root, exist_ok=True)
    render(1024, False).save(os.path.join(root, "icon-1024.png"))
    with tempfile.TemporaryDirectory() as tmp:
        iconset = os.path.join(tmp, "Ferma.iconset")
        os.makedirs(iconset)
        for base in (16, 32, 128, 256, 512):
            for scale in (1, 2):
                px = base * scale
                name = f"icon_{base}x{base}" + ("@2x" if scale == 2 else "") + ".png"
                render(px, px <= 32).save(os.path.join(iconset, name))
        subprocess.run(["iconutil", "-c", "icns", iconset, "-o", os.path.join(root, "Ferma.icns")], check=True)
    layer_images(root)
    print("assets/icon: Ferma.icns, icon-1024.png, Ferma.icon/Assets")


if __name__ == "__main__":
    sys.exit(main())
