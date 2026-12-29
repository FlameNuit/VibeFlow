"""Makes the logo, the favicon and the icons of the packages from the VibeFlow logo
(assets/brand/vibeflow.png, a copy of ressources_docs/assets/vibeflow.png).

Requires Pillow. Run again after replacing the logo:
    python scripts/gen_icons.py
Output: crates/frontend/vibeflow-ui/public/{logo.png,favicon.ico} and
crates/apps/vibeflow-desktop/icons (used by the desktop application and the installer).
"""

from collections import deque
from pathlib import Path

from PIL import Image

ROOT = Path(__file__).resolve().parent.parent
SOURCE = ROOT / "assets/brand/vibeflow.png"
ICONS = ROOT / "crates/apps/vibeflow-desktop/icons"
PUBLIC = ROOT / "crates/frontend/vibeflow-ui/public"
SIZE = 1024
# Specks smaller than this (in pixels of the source) are left out.
SPECK = 400


def without_specks(img):
    """Clears the small isolated spots around the drawing."""
    alpha = img.getchannel("A")
    w, h = img.size
    seen = bytearray(w * h)
    data = alpha.load()
    for y0 in range(h):
        for x0 in range(w):
            if seen[y0 * w + x0] or data[x0, y0] <= 16:
                continue
            spot, todo = [], deque([(x0, y0)])
            seen[y0 * w + x0] = 1
            while todo:
                x, y = todo.popleft()
                spot.append((x, y))
                for nx, ny in ((x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1)):
                    if 0 <= nx < w and 0 <= ny < h and not seen[ny * w + nx] and data[nx, ny] > 16:
                        seen[ny * w + nx] = 1
                        todo.append((nx, ny))
            if len(spot) < SPECK:
                for x, y in spot:
                    img.putpixel((x, y), (0, 0, 0, 0))
    # The faint pixels left around the cleared spots.
    clean = img.getchannel("A").point(lambda v: v if v > 16 else 0)
    img.putalpha(clean)
    return img


def square(img, margin):
    """Centres the drawing on a transparent square, `margin` being a share of the side."""
    img = img.crop(img.getchannel("A").getbbox())
    inner = round(SIZE * (1 - 2 * margin))
    scale = inner / max(img.size)
    img = img.resize((round(img.width * scale), round(img.height * scale)), Image.LANCZOS)
    out = Image.new("RGBA", (SIZE, SIZE), (0, 0, 0, 0))
    out.paste(img, ((SIZE - img.width) // 2, (SIZE - img.height) // 2), img)
    return out


def main():
    drawing = without_specks(Image.open(SOURCE).convert("RGBA"))
    # Small icons get a thinner margin: the logo is wider than it is tall.
    large, small = square(drawing, 0.06), square(drawing, 0.02)
    shrink = lambda img, s: img.resize((s, s), Image.LANCZOS)
    ICONS.mkdir(parents=True, exist_ok=True)
    for name, size in (("32x32.png", 32), ("128x128.png", 128), ("128x128@2x.png", 256), ("icon.png", 512)):
        shrink(large if size > 48 else small, size).save(ICONS / name)
    sizes = (16, 24, 32, 48, 64, 128, 256)
    frames = [shrink(large if s > 48 else small, s) for s in sizes]
    frames[-1].save(ICONS / "icon.ico", sizes=[(s, s) for s in sizes], append_images=frames[:-1])
    large.save(ICONS / "icon.icns")
    shrink(large, 256).save(PUBLIC / "logo.png", optimize=True)
    favicon = frames[:4]
    favicon[-1].save(PUBLIC / "favicon.ico", sizes=[(s, s) for s in sizes[:4]], append_images=favicon[:-1])


if __name__ == "__main__":
    main()
