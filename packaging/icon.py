"""Draws the application icon: a tenon going into its mortise. usage: uv run --with pillow packaging/icon.py OUT.iconset"""
import math, os, subprocess, sys
from PIL import Image, ImageDraw, ImageFilter

S = 2048
def iso(x, y, z):  # seen from the right, front, above
    k = 118
    return (S / 2 + (x + y) * math.cos(math.radians(30)) * k, S / 2 + 84 + (x - y) * math.sin(math.radians(30)) * k - z * k)

def box(d, o, s, top, left, right):
    x, y, z = o; a, b, c = s
    P = lambda i, j, k: iso(x + i * a, y + j * b, z + k * c)
    d.polygon([P(0, 0, 1), P(1, 0, 1), P(1, 1, 1), P(0, 1, 1)], fill=top)
    d.polygon([P(0, 0, 0), P(1, 0, 0), P(1, 0, 1), P(0, 0, 1)], fill=left)
    d.polygon([P(1, 0, 0), P(1, 1, 0), P(1, 1, 1), P(1, 0, 1)], fill=right)

img = Image.new("RGBA", (S, S), (0, 0, 0, 0))
m, r = int(S * 0.098), int(S * 0.18)
mask = Image.new("L", (S, S), 0)
ImageDraw.Draw(mask).rounded_rectangle([m, m, S - m, S - m], r, fill=255)
bg = Image.new("RGBA", (S, S))
bd = ImageDraw.Draw(bg)
for i in range(S):
    t = i / S
    bd.line([(0, i), (S, i)], fill=(int(52 - 24 * t), int(66 - 30 * t), int(88 - 38 * t), 255))
sh = Image.new("RGBA", (S, S), (0, 0, 0, 0)); sh.paste((0, 0, 0, 90), (0, 24), mask)
img = Image.alpha_composite(img, sh.filter(ImageFilter.GaussianBlur(26)))
img.paste(bg, (0, 0), mask)
d = ImageDraw.Draw(img)
steel = ((222, 230, 240, 255), (150, 165, 186, 255), (112, 127, 150, 255))
hot = ((255, 160, 92, 255), (232, 108, 38, 255), (190, 80, 22, 255))
dark = ((60, 72, 92, 255),) * 3
# mortise block: four walls around the pocket, back to front
box(d, (-3, 1, -3.1), (6, 2, 2.6), *steel)
box(d, (-3, -1.02, -3.1), (1.8, 2.04, 2.6), *steel)
d.polygon([iso(-1.2, -1, -0.5), iso(1.2, -1, -0.5), iso(1.2, 1, -0.5), iso(-1.2, 1, -0.5)], fill=(44, 54, 72, 255))
# the tenon and its shoulder
box(d, (-1.2, -1, -0.9), (2.4, 2, 2.1), *hot)
box(d, (1.2, -1.02, -3.1), (1.8, 2.04, 2.6), *steel)
box(d, (-3, -3, -3.1), (6, 2, 2.6), *steel)
box(d, (-2.2, -2, 1.2), (4.4, 4, 2.4), *hot)
out = sys.argv[1]
os.makedirs(out, exist_ok=True)
img.resize((1024, 1024), Image.LANCZOS).save("packaging/icon.png")
for s in (16, 32, 128, 256, 512):
    for k in (1, 2):
        img.resize((s * k, s * k), Image.LANCZOS).save(f"{out}/icon_{s}x{s}{'@2x' if k == 2 else ''}.png")
if sys.platform == "darwin":
    subprocess.check_call(["iconutil", "-c", "icns", out, "-o", "packaging/Tenon.icns"])
