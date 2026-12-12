"""Generate assets/lamzuctl.ico: the tray's mouse glyph on a dark tile.

The glyph is the same geometry as the tray icon (crates/lamzud/src/icon.rs):
a capsule outline with a short wheel bar, drawn on a 32-unit grid. Here it is
anti-aliased and centred on a rounded tile in the app's dark tokens, so it
reads on light and dark taskbars alike.

Standard library only. Usage: python -I scripts/gen-app-icon.py [preview.png]
"""

import struct
import sys
import zlib
from pathlib import Path

SIZES = [16, 20, 24, 32, 40, 48, 64, 256]

TILE = (0x1A, 0x1A, 0x19)  # dark surface
EDGE = (0x2A, 0x2A, 0x28)  # dark border
INK = (0xED, 0xED, 0xEC)  # dark text

# Glyph geometry on the tray's 32-unit grid (icon.rs).
CX, HALF_W, TOP, BOTTOM = 15.5, 9.0, 2.0, 29.0
WHEEL_Y = (7.0, 12.0)
GLYPH_H = BOTTOM - TOP + 2.0  # outer height including the stroke


def capsule_dist(x, y):
    """Signed distance to the capsule's centre line ring (tray units)."""
    dx = abs(x - CX)
    cy = min(max(y, TOP + HALF_W), BOTTOM - HALF_W)
    return ((dx * dx) + (y - cy) ** 2) ** 0.5 - HALF_W


def rounded_rect_inside(px, py, size, radius, inset=0.0):
    lo, hi = inset, size - inset
    r = radius - inset
    qx = min(max(px, lo + r), hi - r)
    qy = min(max(py, lo + r), hi - r)
    return (px - qx) ** 2 + (py - qy) ** 2 <= r * r


def render(size):
    frac = 0.74 if size <= 24 else 0.66
    scale = frac * size / GLYPH_H
    # Keep the stroke legible at small sizes (at least ~1.3 px).
    half_stroke = max(1.0 * scale, 0.65) / scale
    # Glyph origin so its outer box is centred on the tile.
    ox = size / 2 - CX * scale
    oy = size / 2 - (TOP - 1.0 + GLYPH_H / 2) * scale
    radius = size * 0.225
    edge_w = max(size / 64, 0.0) if size >= 32 else 0.0

    ss = 4
    rows = []
    for y in range(size):
        row = []
        for x in range(size):
            acc = [0.0, 0.0, 0.0, 0.0]
            for sy in range(ss):
                for sx in range(ss):
                    px = x + (sx + 0.5) / ss
                    py = y + (sy + 0.5) / ss
                    if not rounded_rect_inside(px, py, size, radius):
                        continue
                    gx = (px - ox) / scale
                    gy = (py - oy) / scale
                    glyph = abs(capsule_dist(gx, gy)) <= half_stroke or (
                        abs(gx - CX) <= half_stroke and WHEEL_Y[0] <= gy <= WHEEL_Y[1]
                    )
                    if glyph:
                        c = INK
                    elif edge_w and not rounded_rect_inside(px, py, size, radius, edge_w):
                        c = EDGE
                    else:
                        c = TILE
                    acc[0] += c[0]
                    acc[1] += c[1]
                    acc[2] += c[2]
                    acc[3] += 1
            n = acc[3]
            if n:
                row.append((round(acc[0] / n), round(acc[1] / n), round(acc[2] / n), round(255 * n / (ss * ss))))
            else:
                row.append((0, 0, 0, 0))
        rows.append(row)
    return rows


def png(rows):
    size = len(rows)
    raw = b"".join(b"\x00" + bytes(v for px in r for v in px) for r in rows)

    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    ihdr = struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b"")


def dib(rows):
    """32-bit BGRA DIB with an all-zero AND mask (alpha carries the shape)."""
    size = len(rows)
    header = struct.pack("<IiiHHIIiiII", 40, size, size * 2, 1, 32, 0, 0, 0, 0, 0, 0)
    pixels = b"".join(bytes((b, g, r, a)) for row in reversed(rows) for (r, g, b, a) in row)
    mask_row = ((size + 31) // 32) * 4
    return header + pixels + b"\x00" * (mask_row * size)


def ico(images):
    out = struct.pack("<HHH", 0, 1, len(images))
    offset = 6 + 16 * len(images)
    blobs = []
    for size, rows in images:
        blob = png(rows) if size >= 256 else dib(rows)
        dim = 0 if size >= 256 else size
        out += struct.pack("<BBBBHHII", dim, dim, 0, 0, 1, 32, len(blob), offset)
        offset += len(blob)
        blobs.append(blob)
    return out + b"".join(blobs)


def main():
    root = Path(__file__).resolve().parent.parent
    images = [(s, render(s)) for s in SIZES]
    out = root / "assets" / "lamzuctl.ico"
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_bytes(ico(images))
    print(f"wrote {out}")
    if len(sys.argv) > 1:
        # Preview: every size side by side on a light and a dark strip.
        Path(sys.argv[1]).write_bytes(png(images[-1][1]))
        for s, rows in images[:-1]:
            Path(sys.argv[1]).with_name(f"icon-{s}.png").write_bytes(png(rows))
        print(f"wrote previews next to {sys.argv[1]}")


if __name__ == "__main__":
    main()
