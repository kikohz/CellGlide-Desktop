#!/usr/bin/env python3
"""Turn the globe's land map (windows/CellGlide.App/Assets/Map/globe-map.png, COBE's 256 x 128
1-bit map, the Mac's) into the bits the Linux globe embeds (crates/cg-gui/assets/globe-land.bin).

iced is built with `image-without-codecs`, so the window cannot decode a PNG itself. The output is
256 x 128 bits, rows top (north) to bottom, each row's pixels left to right, most significant bit
first: 4096 bytes, 1 for land. Run this again after globe-map.png changes. Standard library only;
reads a 1-bit greyscale, non-interlaced PNG, which is what the map is."""
import struct
import sys
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SOURCE = ROOT / "windows/CellGlide.App/Assets/Map/globe-map.png"
TARGET = ROOT / "crates/cg-gui/assets/globe-land.bin"


def paeth(a, b, c):
    p = a + b - c
    pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
    if pa <= pb and pa <= pc:
        return a
    return b if pb <= pc else c


def decode_bits(png):
    """(width, height, rows) of a 1-bit greyscale, non-interlaced PNG; each row is its packed
    bytes, most significant bit first, as the PNG stores them."""
    assert png[:8] == b"\x89PNG\r\n\x1a\n", "not a PNG"
    pos, data, header = 8, b"", None
    while pos < len(png):
        (length,) = struct.unpack(">I", png[pos : pos + 4])
        kind = png[pos + 4 : pos + 8]
        body = png[pos + 8 : pos + 8 + length]
        if kind == b"IHDR":
            header = struct.unpack(">IIBBBBB", body)
        elif kind == b"IDAT":
            data += body
        pos += 12 + length
    width, height, depth, colour, _, _, interlace = header
    assert (depth, colour, interlace) == (1, 0, 0), "expected 1-bit greyscale, not interlaced"
    raw = zlib.decompress(data)
    stride = (width + 7) // 8
    rows, previous, at = [], bytes(stride), 0
    for _ in range(height):
        kind, line = raw[at], bytearray(raw[at + 1 : at + 1 + stride])
        at += 1 + stride
        for i in range(stride):
            left = line[i - 1] if i else 0
            up = previous[i]
            corner = previous[i - 1] if i else 0
            if kind == 1:
                line[i] = (line[i] + left) & 0xFF
            elif kind == 2:
                line[i] = (line[i] + up) & 0xFF
            elif kind == 3:
                line[i] = (line[i] + (left + up) // 2) & 0xFF
            elif kind == 4:
                line[i] = (line[i] + paeth(left, up, corner)) & 0xFF
            else:
                assert kind == 0, f"unknown filter {kind}"
        rows.append(bytes(line))
        previous = line
    return width, height, rows


def main():
    width, height, rows = decode_bits(SOURCE.read_bytes())
    assert (width, height) == (256, 128), (width, height)
    TARGET.write_bytes(b"".join(rows))
    print(f"wrote {TARGET.relative_to(ROOT)} ({width} x {height} bits)")


if __name__ == "__main__":
    sys.exit(main())
