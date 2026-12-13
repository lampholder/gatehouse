"""Makes the menu bar's traffic frames (docs/design/traffic/).

Copies the designer's frames as they are, makes the open-door icon the
designer's idle frame (so a loop starts and ends on the same pixels), and
makes each frame again with the "needs you" dot: the doorway from the frame,
everything else from the dot icon. The doorway and the dot don't overlap.

Run from the repo root: python3 -I scripts/tray-traffic-frames.py <frames dir>
"""

import shutil
import struct
import sys
import zlib
from pathlib import Path

TRAY = Path("src-tauri/icons/tray")
# The doorway's box at @2x (x 6.5 to 11.5, y 8.5 to 16.5), a pixel wider.
BOX_X, BOX_Y = range(12, 24), range(16, 34)


def load(p):
    d = Path(p).read_bytes()
    i, idat = 8, b""
    while i < len(d):
        (n,) = struct.unpack(">I", d[i : i + 4])
        t, c = d[i + 4 : i + 8], d[i + 8 : i + 8 + n]
        i += 12 + n
        if t == b"IHDR":
            w, h, depth, kind = struct.unpack(">IIBB", c[:10])
            assert (depth, kind) == (8, 6), p
        elif t == b"IDAT":
            idat += c
    raw, stride, rows, prev, k = zlib.decompress(idat), w * 4, [], bytearray(w * 4), 0
    for _ in range(h):
        f, line = raw[k], bytearray(raw[k + 1 : k + 1 + stride])
        k += 1 + stride
        for x in range(stride):
            a = line[x - 4] if x >= 4 else 0
            b = prev[x]
            c = prev[x - 4] if x >= 4 else 0
            if f == 1:
                line[x] = (line[x] + a) & 255
            elif f == 2:
                line[x] = (line[x] + b) & 255
            elif f == 3:
                line[x] = (line[x] + (a + b) // 2) & 255
            elif f == 4:
                pp = a + b - c
                pa, pb, pc = abs(pp - a), abs(pp - b), abs(pp - c)
                line[x] = (line[x] + (a if pa <= pb and pa <= pc else b if pb <= pc else c)) & 255
        rows.append(line)
        prev = line
    return w, h, rows


def save(p, w, h, rows):
    def chunk(t, c):
        return struct.pack(">I", len(c)) + t + c + struct.pack(">I", zlib.crc32(t + c))

    raw = b"".join(b"\0" + bytes(r) for r in rows)
    Path(p).write_bytes(
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(raw, 9))
        + chunk(b"IEND", b"")
    )


def doorway_from(base, frame):
    rows = [bytearray(r) for r in base]
    for y in BOX_Y:
        for x in BOX_X:
            rows[y][4 * x : 4 * x + 4] = frame[y][4 * x : 4 * x + 4]
    return rows


def main(src):
    src = Path(src)
    idle = src / "idle-open-door@2x.png"
    shutil.copyfile(idle, TRAY / "live@2x.png")
    shutil.copyfile(src / "idle-open-door.svg", TRAY / "live.svg")
    w, h, idle_px = load(idle)
    _, _, dot = load(TRAY / "needs-you-live@2x.png")
    # The dot icon's arch, from the idle frame, so it matches every frame.
    save(TRAY / "needs-you-live@2x.png", w, h, doorway_from(dot, idle_px))
    _, _, dot = load(TRAY / "needs-you-live@2x.png")
    for way in ("reads", "writes"):
        for n in range(7):
            name = f"traffic-{way}-{n}"
            shutil.copyfile(src / way / f"{name}@2x.png", TRAY / "traffic" / f"{way}-{n}@2x.png")
            shutil.copyfile(src / way / f"{name}.svg", TRAY / "traffic" / f"{way}-{n}.svg")
            _, _, frame = load(src / way / f"{name}@2x.png")
            save(TRAY / "traffic" / f"{way}-{n}-dot@2x.png", w, h, doorway_from(dot, frame))


if __name__ == "__main__":
    main(sys.argv[1])
