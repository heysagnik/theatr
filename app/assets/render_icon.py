"""Renders the Theatr icon: a glossy 3D tile carrying a raised glass voice waveform.

    python assets/render_icon.py [preview.png]

Writes theatr-master.png, theatr.ico and theatr-paused.ico next to this file.
Needs numpy and Pillow (to render only; the app embeds the results).
Shapes are signed distance fields, turned into height fields and lit.
"""
import struct
import sys
from pathlib import Path

import numpy as np
from PIL import Image

HERE = Path(__file__).resolve().parent
R = 2048                      # render resolution of the large sizes
U = R / 1024                  # one design unit (the design is 1024 wide)
SIZES = [16, 20, 24, 32, 48, 64, 128, 256]

yy, xx = (np.mgrid[0:R, 0:R].astype(np.float32) + 0.5) / U

LOOKS = {
    # tile gradient (top left, bottom right), side wall, glow, capsule (top, bottom)
    False: dict(top=(86, 168, 255), bottom=(48, 40, 190), side=((44, 48, 168), (14, 12, 74)),
                glow=(96, 226, 255), cap=((255, 255, 255), (202, 232, 255)),
                shadow=(10, 14, 82)),
    True: dict(top=(166, 174, 190), bottom=(70, 75, 92), side=((82, 87, 104), (34, 36, 48)),
               glow=(214, 220, 232), cap=((255, 255, 255), (222, 226, 234)),
                shadow=(24, 26, 36)),
}


def box(cx, cy, hw, hh, r, dy=0.0):
    """Distance to a rounded box, negative inside."""
    qx = np.abs(xx - cx) - (hw - r)
    qy = np.abs(yy - cy - dy) - (hh - r)
    return np.hypot(np.maximum(qx, 0), np.maximum(qy, 0)) + np.minimum(np.maximum(qx, qy), 0) - r


def squircle(dy=0.0):
    """The tile: continuous-curvature corners (a p-norm instead of a circle)."""
    hw, r, p = 424.0, 250.0, 2.7
    qx = np.abs(xx - 512) - (hw - r)
    qy = np.abs(yy - 488 - dy) - (hw - r)
    corner = (np.maximum(qx, 0) ** p + np.maximum(qy, 0) ** p) ** (1 / p)
    return corner + np.minimum(np.maximum(qx, qy), 0) - r


def cover(d):
    return np.clip(0.5 - d * U, 0, 1)


def smooth(a, b, x):
    t = np.clip((x - a) / (b - a), 0, 1)
    return t * t * (3 - 2 * t)


def blur(a, sigma):
    """Gaussian blur through the FFT (sigma in design units)."""
    s = sigma * U
    pad = int(3 * s) + 2
    b = np.pad(a, pad)
    fy = np.fft.fftfreq(b.shape[0])[:, None]
    fx = np.fft.rfftfreq(b.shape[1])[None, :]
    g = np.exp(-2 * (np.pi * s) ** 2 * (fx * fx + fy * fy))
    return np.fft.irfft2(np.fft.rfft2(b) * g, b.shape)[pad:-pad, pad:-pad].astype(np.float32)


def rgb(c):
    return np.array(c, np.float32) / 255


def mix(a, b, t):
    return a + (b - a) * t[..., None]


def over(dst, colour, a):
    """Composite onto a premultiplied RGBA canvas."""
    a = np.clip(a, 0, 1)[..., None]
    src = np.concatenate([np.broadcast_to(colour, (R, R, 3)) * a, a], axis=2)
    return (src + dst * (1 - a)).astype(np.float32)


def normals(height):
    gy, gx = np.gradient(height, 1 / U)
    n = np.dstack([-gx, -gy, np.ones_like(gx)])
    return n / np.linalg.norm(n, axis=2, keepdims=True)


def unit(*v):
    v = np.array(v, np.float32)
    return v / np.linalg.norm(v)


KEY = unit(-0.45, -0.72, 0.62)        # soft key light, above and to the left
RIM = unit(0.55, 0.65, 0.35)          # bounce light from below right
EYE = unit(0, 0, 1)


def spec(n, light, power):
    return np.clip(n @ unit(*(light + EYE)), 0, 1) ** power


def bevel(d, radius, lift=1.0):
    """A quarter-round edge of the given radius rising to a flat top."""
    t = np.clip(-d / radius, 0, 1)
    return radius * lift * np.sqrt(np.clip(t * (2 - t), 0, 1))


def bars(paused):
    """(centre x, half width, half height)"""
    if paused:
        return [(424, 54, 188), (600, 54, 188)]
    return [(290, 50, 116), (438, 50, 254), (586, 50, 180), (734, 50, 82)]


def render(paused, shadow=True):
    look = LOOKS[paused]
    img = np.zeros((R, R, 4), np.float32)
    face_d = squircle()
    face = cover(face_d)

    # contact shadow and soft ambient shadow
    if shadow:
        img = over(img, rgb((6, 8, 36)), blur(cover(squircle(62)), 34) * 0.34)
        img = over(img, rgb((6, 8, 36)), blur(cover(squircle(50)), 9) * 0.34)

    # thickness: the side wall, extruded downwards
    depth = 46
    for dy in range(depth, 0, -2):
        t = smooth(depth * 0.1, depth, np.full((R, R), dy, np.float32))
        wall = mix(rgb(look["side"][0]), rgb(look["side"][1]), t)
        wall = wall + (0.16 * np.exp(-((xx - 300) / 190) ** 2))[..., None] * rgb(look["glow"])
        img = over(img, np.clip(wall, 0, 1), cover(squircle(dy)))

    # the face: diagonal gradient, pillowed, with a rounded bevel
    along = smooth(120, 900, (xx - 512) * 0.34 + (yy - 488) * 0.94 + 488)
    colour = mix(rgb(look["top"]), rgb(look["bottom"]), along)
    dome = 70 * np.clip(1 - ((xx - 512) / 560) ** 2 - ((yy - 488) / 560) ** 2, 0, 1)
    n = normals(bevel(face_d, 54) + dome)
    diffuse = np.clip(n @ KEY, 0, 1)
    colour = colour * (0.62 + 0.55 * diffuse)[..., None]
    # inner glow pooling behind the waveform
    pool = np.exp(-(((xx - 512) / 300) ** 2 + ((yy - 540) / 250) ** 2))
    colour = colour + (pool * 0.34)[..., None] * rgb(look["glow"])
    colour = colour + (spec(n, KEY, 38) * 0.55)[..., None]
    edge = smooth(-60, 0, face_d)
    colour = colour + (edge * np.clip(n @ RIM, 0, 1) * 0.55)[..., None] * rgb(look["glow"])
    # a crisp light catching the upper lip
    lip = smooth(-13, -4, face_d) * smooth(560, 120, yy + (xx - 512) * 0.25)
    colour = colour + (lip * 0.7)[..., None]
    # glossy sheet across the top, ending in a soft curved edge
    arc = np.hypot(xx - 430, yy + 560) - 940
    gloss = smooth(3, -3, arc) * smooth(-30, -44, face_d) * (0.05 + 0.20 * smooth(440, 90, yy))
    colour = mix(np.clip(colour, 0, 1), np.ones(3, np.float32), gloss)
    img = over(img, np.clip(colour, 0, 1), face)

    shapes = [(box(cx, 488, hw, hh, hw), cx, hw, hh) for cx, hw, hh in bars(paused)]
    union = np.minimum.reduce([s[0] for s in shapes])

    # light spilling from the capsules, then their shadows on the tile
    img[..., :3] += (blur(cover(union - 12), 30) * 0.34 * face)[..., None] * rgb(look["glow"])
    shade = sum(cover(box(cx + 16, 488, hw - 2, hh, hw - 2, 40)) for cx, hw, hh in bars(paused))
    img = over(img, rgb(look["shadow"]), blur(np.clip(shade, 0, 1).astype(np.float32), 17) * 0.55 * face)
    contact = blur(cover(union - 3).astype(np.float32), 7)
    img = over(img, rgb(look["shadow"]), contact * 0.30 * face)

    # raised glass capsules
    for d, cx, hw, hh in shapes:
        n = normals(bevel(d, hw, 0.95))
        down = smooth(488 - hh, 488 + hh, yy)
        body = mix(rgb(look["cap"][0]), rgb(look["cap"][1]), down)
        diffuse = np.clip(n @ KEY, 0, 1)
        body = body * (0.84 + 0.24 * diffuse)[..., None]
        side = np.clip(1 - n[..., 2], 0, 1)
        body = mix(body, rgb(look["top"]), side * 0.30 * smooth(-0.2, 0.8, n @ RIM + 0.25))
        body = body + (side ** 2 * np.clip(n @ RIM, 0, 1) * 0.9)[..., None] * rgb(look["glow"])
        body = body + (spec(n, KEY, 60) * 0.9)[..., None]
        # the long reflection of a soft box down the left of each capsule
        streak = cover(box(cx - hw * 0.40, 488 - hh * 0.12, hw * 0.13, hh * 0.66, hw * 0.13))
        body = mix(np.clip(body, 0, 1), np.ones(3, np.float32), blur(streak.astype(np.float32), 4) * 0.9)
        img = over(img, np.clip(body, 0, 1), cover(d))

    return np.clip(img, 0, 1)


def to_image(premultiplied):
    a = premultiplied[..., 3:]
    colour = np.where(a > 0, premultiplied[..., :3] / np.maximum(a, 1e-6), 0)
    out = np.dstack([np.clip(colour, 0, 1), a])
    return Image.fromarray((out * 255 + 0.5).astype(np.uint8), "RGBA")


def shrink(image, size):
    return image.convert("RGBa").resize((size, size), Image.LANCZOS).convert("RGBA")


# Small sizes are drawn on the pixel grid instead of scaled down.
# size: (corner radius, bars as (left, width, height)), pause bars likewise
SMALL = {
    16: (3.6, [(2, 2, 6), (5, 2, 12), (8, 2, 8), (11, 2, 4)], [(4, 3, 8), (9, 3, 8)]),
    20: (4.5, [(3, 2, 8), (7, 2, 14), (11, 2, 10), (15, 2, 4)], [(5, 4, 10), (11, 4, 10)]),
    24: (5.4, [(3, 3, 8), (8, 3, 18), (13, 3, 12), (18, 3, 6)], [(6, 4, 12), (14, 4, 12)]),
    32: (7.4, [(5, 4, 10), (11, 4, 22), (17, 4, 16), (23, 4, 8)], [(8, 6, 16), (18, 6, 16)]),
}


def small(size, paused, k=16):
    look = LOOKS[paused]
    radius, wave, pause = SMALL[size]
    n = size * k
    y, x = (np.mgrid[0:n, 0:n].astype(np.float32) + 0.5) / k

    def rounded(l, t, r, b, rad):
        qx = np.maximum(np.maximum(l + rad - x, x - r + rad), 0)
        qy = np.maximum(np.maximum(t + rad - y, y - b + rad), 0)
        return (x >= l) & (x <= r) & (y >= t) & (y <= b) & (qx * qx + qy * qy <= rad * rad)

    tile = rounded(0, 0, size, size, radius)
    lip = max(1.0, size / 24)                     # the visible thickness
    face = rounded(0, 0, size, size - lip, radius)
    t = (y / size * 0.8 + x / size * 0.2)
    top, bottom = rgb(look["top"]), rgb(look["bottom"])
    colour = mix(top * 0.98, bottom * 1.04, np.clip(t, 0, 1))
    colour = np.where(face[..., None], colour, rgb(look["side"][1]) * 1.25)
    highlight = face & ~rounded(0, 1, size, size + 1, radius) & (y < size * 0.45)
    colour = mix(colour, np.ones(3, np.float32), highlight * 0.55)
    bars_ = pause if paused else wave
    centre = (size - lip) / 2
    centre = np.floor(centre + 0.5)
    for left, w, h in bars_:
        rad = w / 2 if w >= 3 else 0.7
        cast = rounded(left + 0.3, centre - h / 2 + 1, left + w + 0.3, centre + h / 2 + 1, rad)
        colour = mix(colour, rgb(look["shadow"]), (cast & face) * 0.38)
    for left, w, h in bars_:
        rad = w / 2 if w >= 3 else 0.7
        bar = rounded(left, centre - h / 2, left + w, centre + h / 2, rad)
        fill = mix(rgb(look["cap"][0]), rgb(look["cap"][1]), np.clip((y - centre + h / 2) / h, 0, 1))
        colour = np.where(bar[..., None], fill, colour)
    a = tile.astype(np.float32)[..., None]
    pre = np.dstack([colour * a, a]).reshape(size, k, size, k, 4).mean(axis=(1, 3))
    return to_image(pre.astype(np.float32))


def dib(image):
    """An icon image as .ico files and resources store it: header, BGRA bottom-up, mask."""
    w, h = image.size
    head = struct.pack("<IiiHHIIiiII", 40, w, h * 2, 1, 32, 0, 0, 0, 0, 0, 0)
    pixels = image.transpose(Image.FLIP_TOP_BOTTOM).tobytes("raw", "BGRA")
    return head + pixels + bytes((w + 31) // 32 * 4 * h)


def write_ico(path, images):
    blobs = [dib(i) for i in images]
    offset = 6 + 16 * len(blobs)
    head = struct.pack("<HHH", 0, 1, len(blobs))
    for image, blob in zip(images, blobs):
        s = image.width % 256
        head += struct.pack("<BBBBHHII", s, s, 0, 0, 1, 32, len(blob), offset)
        offset += len(blob)
    path.write_bytes(head + b"".join(blobs))


def preview(path, icons):
    sheet = Image.new("RGBA", (1240, 1160), (243, 243, 243, 255))
    sheet.paste((32, 32, 32, 255), (0, 580, 1240, 1160))
    for top in (0, 580):
        for paused, dx in ((False, 0), (True, 620)):
            set_ = icons[paused]
            sheet.alpha_composite(shrink(set_["master"], 360), (dx + 10, top + 10))
            sheet.alpha_composite(set_[128], (dx + 400, top + 40))
            sheet.alpha_composite(set_[64], (dx + 432, top + 200))
            sheet.alpha_composite(set_[48], (dx + 440, top + 290))
            x = dx + 20
            for s in (16, 20, 24, 32):
                sheet.alpha_composite(set_[s].resize((s * 4, s * 4), Image.NEAREST), (x, top + 390))
                sheet.alpha_composite(set_[s], (x + s * 2 - s // 2, top + 540 - s // 2))
                x += s * 4 + 24
    sheet.save(path)


def main():
    icons = {}
    for paused in (False, True):
        master = to_image(render(paused))
        master = shrink(master, 1024)
        flush = to_image(render(paused, shadow=False))
        # mid sizes: no drop shadow, cropped so the tile fills the pixels
        crop = flush.crop(tuple(int(v * U) for v in (62, 61, 962, 961)))
        set_ = {"master": master}
        for s in SIZES:
            if s in SMALL:
                set_[s] = small(s, paused)
            elif s <= 64:
                set_[s] = shrink(crop, s)
            else:
                set_[s] = shrink(master, s)
        icons[paused] = set_
        write_ico(HERE / ("theatr-paused.ico" if paused else "theatr.ico"),
                  [set_[s] for s in SIZES if not paused or s <= 64])
    icons[False]["master"].save(HERE / "theatr-master.png")
    if len(sys.argv) > 1:
        preview(sys.argv[1], icons)


if __name__ == "__main__":
    main()
