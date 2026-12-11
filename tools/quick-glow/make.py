"""Makes crates/fb/ui/quick/glow.png, the quick message bar's soft glow (docs/quick-message.md 2.2).

Run from the repository's root with any Python 3 (standard library only): python tools/quick-glow/make.py

The picture is the glow around the bar at its smallest, a round dot as tall as the pill (QuickLook.h), drawn SCALE
times finer than a logical pixel. `QuickBar` in quick.slint cuts it at its middle column and its middle row into
nine pieces and stretches the middle ones to the pill's size. The alpha falls from PEAK at the pill's edge to 0 at
REACH out, on a smooth curve with no slope at either end, so no band and no edge shows. Max, 2026-12-11: "the glow
... is too harsh on dark bgs ... i'd like the gradient or fade glow to be more gradual". One picture, not stacked
layers: the software renderer rounds each blend down, so 20 thin layers turned the tint a dark blue.

The numbers here must match QuickLook in quick.slint: H (h), REACH (glow-reach) and SCALE (glow-scale). The
glow's drop (glow-drop) is where quick.slint places the picture, not part of it.
"""

import math
import pathlib
import struct
import zlib

H = 52  # The pill's height on one line (logical px).
REACH = 18  # How far the glow reaches out from the pill's edge (logical px).
SCALE = 4  # Picture px per logical px.
PEAK = 0.2  # The glow's alpha at the pill's edge.
TINT = (0x8C, 0x84, 0xE6)  # A greyed violet.


def fade(t: float) -> float:
    """1 at the pill's edge (t = 0), 0 at the glow's reach (t = 1), flat at both ends."""
    t = min(max(t, 0.0), 1.0)
    return (1 - t) * (1 - t) * (1 + 2 * t)


def picture() -> tuple[int, bytes]:
    r = H / 2
    # The middle column and row (`mid`) are the stretched ones; each side of them is (r + REACH) logical px.
    mid = int((r + REACH) * SCALE)
    size = 2 * mid + 1
    rows = bytearray()
    for j in range(size):
        rows.append(0)  # PNG filter: none.
        dy = (j - mid) / SCALE  # From the dot's middle.
        for i in range(size):
            dx = (i - mid) / SCALE
            out = math.hypot(dx, dy) - r
            a = round(255 * PEAK * fade(out / REACH))
            rows += bytes((*TINT, a))
    return size, bytes(rows)


def png(size: int, rows: bytes) -> bytes:
    def chunk(kind: bytes, data: bytes) -> bytes:
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    head = struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", head) + chunk(b"IDAT", zlib.compress(rows, 9)) + chunk(b"IEND", b"")


if __name__ == "__main__":
    size, rows = picture()
    out = pathlib.Path("crates/fb/ui/quick/glow.png")
    out.write_bytes(png(size, rows))
    print(f"{out}: {size} by {size}")
