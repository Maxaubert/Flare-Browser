"""Build Flare Browser's Windows app icon from the settled artwork, assets/icon/flare-browser-color.svg.

Max settled the icons on 2026-12-07 (the three designs in assets/icon/, compared side by side in
docs/assets/icon-comparison.png). The coloured one is the app icon; the black and white ones are kept
for later uses (a tray, a monochrome mark) and nothing here reads them. Copied from Flare's
tools/make-icon.py.

Writes build/icon.ico (9 frames: 16, 20, 24, 32, 40, 48, 64, 128 and 256 px, the 256 frame PNG-compressed)
and docs/assets/flare-browser-icon.png (256 px, for the README). crates/fb/build.rs puts build/icon.ico
into the exe's resource (icon id 1), so Explorer, the taskbar, Alt+Tab and the title bar show it.

Every frame is rendered straight from the SVG at its own size, never by shrinking another bitmap, so
the 16 px frame is as sharp as the vector allows. The rasteriser is librsvg: `rsvg-convert` when it is
on PATH, else ImageMagick 7 (`magick`), whose Windows build reads SVG with librsvg. The outside of the
round mark stays transparent.

Run: python tools/make-icon.py [--preview <folder>]   (needs Pillow and rsvg-convert or magick on PATH)
`--preview` also writes the 16, 24 and 32 px frames there, scaled up 8 times without smoothing, to check
that the small sizes stay legible.
"""

import argparse
import io
import os
import shutil
import struct
import subprocess
import tempfile
from pathlib import Path

from PIL import Image

ROOT = Path(__file__).resolve().parent.parent
SVG = ROOT / 'assets' / 'icon' / 'flare-browser-color.svg'
OUT = ROOT / 'build' / 'icon.ico'
README = ROOT / 'docs' / 'assets' / 'flare-browser-icon.png'

# Small 16, taskbar 24, large 32 and 48, at 100% to 200% scaling, plus the big Explorer views.
SIZES = [16, 20, 24, 32, 40, 48, 64, 128, 256]
PREVIEW = [16, 24, 32]


def render(px: int, out: Path) -> None:
    """Rasterise the SVG at exactly px x px; a size that comes out wrong fails (nothing resizes)."""
    rsvg = os.environ.get('RSVG_CONVERT') or shutil.which('rsvg-convert')
    if rsvg:
        cmd = [rsvg, '-w', str(px), '-h', str(px), '-f', 'png', '-o', str(out), str(SVG)]
    else:
        magick = os.environ.get('MAGICK') or shutil.which('magick')
        if not magick:
            raise SystemExit('neither rsvg-convert nor ImageMagick 7 (magick) is on PATH')
        cmd = [magick, '-background', 'none', '-size', f'{px}x{px}', str(SVG), '-depth', '8', f'PNG32:{out}']
    subprocess.run(cmd, check=True)
    got = Image.open(out).size
    if got != (px, px):
        raise SystemExit(f'the SVG rendered at {got}, not {px}x{px}')


def bmp_frame(im: Image.Image) -> bytes:
    """A 32-bit icon bitmap: the BITMAPINFOHEADER (height doubled for the mask), the BGRA rows bottom up,
    then the 1-bit AND mask (all clear: the alpha channel does the work), each row padded to 4 bytes."""
    w, h = im.size
    header = struct.pack('<IiiHHIIiiII', 40, w, h * 2, 1, 32, 0, 0, 0, 0, 0, 0)
    rows = bytearray()
    for y in range(h - 1, -1, -1):
        for x in range(w):
            r, g, b, a = im.getpixel((x, y))
            rows += bytes((b, g, r, a))
    mask_row = ((w + 31) // 32) * 4
    return header + bytes(rows) + bytes(mask_row * h)


def ico(frames: list) -> bytes:
    """An ICO file of `frames`: every frame below 256 px as a 32-bit bitmap, the 256 px one as PNG."""
    blobs = []
    for im in frames:
        if im.size[0] >= 256:
            buf = io.BytesIO()
            im.save(buf, format='PNG', optimize=True)
            blobs.append(buf.getvalue())
        else:
            blobs.append(bmp_frame(im))
    out = struct.pack('<HHH', 0, 1, len(frames))
    offset = 6 + 16 * len(frames)
    for im, blob in zip(frames, blobs):
        w, h = im.size
        out += struct.pack('<BBBBHHII', w % 256, h % 256, 0, 0, 1, 32, len(blob), offset)
        offset += len(blob)
    return out + b''.join(blobs)


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument('--preview', type=Path, help='folder for 8x previews of the small frames')
    args = parser.parse_args()
    OUT.parent.mkdir(parents=True, exist_ok=True)
    README.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp:
        frames = {}
        for n in SIZES:
            path = Path(tmp) / f'frame-{n}.png'
            render(n, path)
            frames[n] = Image.open(path).convert('RGBA')
            frames[n].load()
    OUT.write_bytes(ico([frames[n] for n in SIZES]))
    frames[256].save(README)
    if args.preview:
        args.preview.mkdir(parents=True, exist_ok=True)
        for n in PREVIEW:
            big = frames[n].resize((n * 8, n * 8), Image.NEAREST)
            big.save(args.preview / f'icon-{n}-x8.png')
            frames[n].save(args.preview / f'icon-{n}.png')
    print(f'{OUT.relative_to(ROOT)}: {len(SIZES)} frames, {OUT.stat().st_size} bytes')


if __name__ == '__main__':
    main()
