#!/usr/bin/env python3
"""Generate Ham Observer app icons and splash from src-tauri/icons/logo-source.jpg.

The operator-supplied crest is portrait. Icons are that mark padded to a square
on black. The splash keeps the original aspect.

    python3 scripts/gen-icons.py

Requires Pillow (PIL). On Windows the build script falls back to
`cargo tauri icon` if this can't run.
"""
import os
from PIL import Image

ROOT = os.path.normpath(os.path.join(os.path.dirname(__file__), ".."))
OUT = os.path.join(ROOT, "src-tauri", "icons")
SPLASH = os.path.join(ROOT, "ui", "public", "splash.png")
SRC = os.path.join(OUT, "logo-source.jpg")
os.makedirs(OUT, exist_ok=True)

BLACK = (0, 0, 0, 255)


def load_logo() -> Image.Image:
    if not os.path.isfile(SRC):
        raise SystemExit(f"missing {SRC}")
    return Image.open(SRC).convert("RGBA")


def square_pad(im: Image.Image, size: int) -> Image.Image:
    w, h = im.size
    side = max(w, h)
    canvas = Image.new("RGBA", (side, side), BLACK)
    canvas.paste(im, ((side - w) // 2, (side - h) // 2), im)
    return canvas.resize((size, size), Image.Resampling.LANCZOS)


def main():
    logo = load_logo()
    master = square_pad(logo, 1024)
    master.save(os.path.join(OUT, "icon-source.png"))
    for px, name in [(32, "32x32.png"), (128, "128x128.png"), (256, "128x128@2x.png")]:
        square_pad(logo, px).save(os.path.join(OUT, name))

    ico_sizes = [16, 24, 32, 48, 64, 128, 256]
    square_pad(logo, 256).save(
        os.path.join(OUT, "icon.ico"),
        format="ICO",
        sizes=[(p, p) for p in ico_sizes],
    )

    try:
        square_pad(logo, 1024).save(os.path.join(OUT, "icon.icns"), format="ICNS")
    except Exception as e:  # noqa: BLE001 - icns is best-effort (macOS only)
        print(f"  note: could not write icon.icns ({e}); macOS bundle only.")

    os.makedirs(os.path.dirname(SPLASH), exist_ok=True)
    logo.convert("RGB").save(SPLASH, format="PNG", optimize=True)

    print(f"icons written to {OUT}")
    print(f"splash written to {SPLASH} ({logo.size[0]}x{logo.size[1]})")


if __name__ == "__main__":
    main()
