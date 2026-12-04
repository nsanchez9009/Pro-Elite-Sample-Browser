"""Packs square PNGs into a Windows .ico (PNG entries, Vista and later).
    python3 ico.py out.ico 16.png 32.png ... 256.png
"""
import struct
import sys

out, pngs = sys.argv[1], sys.argv[2:]
blobs = [open(p, "rb").read() for p in pngs]
offset = 6 + 16 * len(blobs)
header = struct.pack("<HHH", 0, 1, len(blobs))
entries = b""
for blob in blobs:
    # Width and height from the PNG's IHDR; 256 is stored as 0.
    w, h = struct.unpack(">II", blob[16:24])
    entries += struct.pack("<BBBBHHII", w % 256, h % 256, 0, 0, 1, 32, len(blob), offset)
    offset += len(blob)
with open(out, "wb") as f:
    f.write(header + entries + b"".join(blobs))
