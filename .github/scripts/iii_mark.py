#!/usr/bin/env python3
"""The iii mark: its one geometry, the favicons drawn from it, and the check that
nothing in this repository draws it any other way.

The same file is `.github/scripts/iii_mark.py` in iii-hq/workers, iii-hq/registry
and iii-hq/iii-cloud. Change the three together; `.github/iii-mark.json` is each
repository's own list of favicons and of the modules that hold the geometry.

The mark is the designer's file (iii-black.svg and iii-white.svg, viewBox
0 0 1075.74 1075.74). On an 8 x 8 grid: three columns 2 wide with 1 between
them, each a 2 x 2 dot over a 2 x 5 stem with 1 between the dot and the stem,
so its bounds are square. The favicon is the mark in black on a white square of
14 x 14 with corners rounded 3 (the owner's, 2026-12-03: rounded, not a circle),
3 from every edge, so a corner's curve ends where the mark begins. The tile is
the same without the rounding, for an apple-touch icon: iOS rounds it itself and
fills a clear pixel with black. The maskable icon puts the mark on a square of
16 x 16, 4 from every edge, inside the safe circle a launcher may crop to.

An SVG favicon in the config may name a `stage`: the icon of a build that is no
stable release, the mark in white on `iii_mark_stages/<stage>.svg`.

    python3 .github/scripts/iii_mark.py check      # CI: every drawing and favicon
    python3 .github/scripts/iii_mark.py generate   # write the favicons the config lists
"""

from __future__ import annotations

import fnmatch
import json
import math
import os
import re
import struct
import subprocess
import sys
import zlib
from pathlib import Path

# The designer's coordinates (iii-black.svg).
DESIGN_SIDE = 1075.74
DESIGN_DOTS = ((0.0, 0.05, 268.94, 268.94), (403.4, 0.05, 268.94, 268.94), (806.81, 0.05, 268.94, 268.94))
DESIGN_STEMS = ((0.0, 403.45, 268.94, 672.24), (403.4, 403.45, 268.94, 672.24), (806.81, 403.45, 268.94, 672.24))

# The same mark on its grid.
GRID = 8
COLUMNS_AT = (0, 3, 6)
COLUMN = 2
DOT = 2
DOT_GAP = 1
STEM = 5

# What any drawing of the mark is held to, in column widths.
RATIOS = (
    ("gap between columns", 0.5),
    ("dot height", 1.0),
    ("gap under the dot", 0.5),
    ("stem height", 2.5),
)
TOLERANCE = 0.01  # relative: the designer's file rounds to 0.01 of 1075.74

# (canvas side, margin, corner radius) in grid units.
LAYOUTS = {"favicon": (14, 3, 3), "tile": (14, 3, 0), "maskable": (16, 4, 0)}

# What is behind the mark for a build that is no stable release: 128 x 128 each.
STAGE_ART = Path(__file__).parent / "iii_mark_stages"
STAGE_SIDE = 128

# The iii.dev favicon that drifted: stems 3 columns tall, bounds 933.61 x 1050.31.
LEGACY = re.compile(r"933\.61|1050\.31|1190\.31|\b700\.21\b")

TEXT_SUFFIXES = {
    ".svg", ".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs", ".html", ".css", ".py",
    ".rs", ".kt", ".swift", ".xml", ".json", ".md", ".mdx", ".vue", ".astro",
}
CODE_SUFFIXES = {".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs", ".vue", ".astro"}

RECT_TAG = re.compile(r"<(?:m\.|motion\.)?rect\b(.*?)/?>", re.S)
RECT_ATTR = re.compile(
    r"(?<![\w-])(x|y|width|height)\s*=\s*(?:\"([^\"]*)\"|'([^']*)'|\{\s*([^{}]*?)\s*\})"
)
RECT_OBJECT = re.compile(
    r"\{[^{}]*?(?<![\w.])x:\s*(-?[\d.]+)\s*,\s*y:\s*(-?[\d.]+)\s*,\s*"
    r"width:\s*(-?[\d.]+)\s*,\s*height:\s*(-?[\d.]+)[^{}]*?\}"
)
NAMES_THE_MARK = re.compile(
    r"\biii(?:['\u2019]s)?[ -](?:mark|logo|wordmark|glyph)\b|\bWordmark\b|\bIii(?:Nav)?(?:Logo|Mark)\b",
    re.I,
)
IMPORT = re.compile(r"(?:\bfrom|\bimport|\brequire\()\s*['\"]([^'\"]+)['\"]")


# ---------------------------------------------------------------- the favicons


def grid_rects(margin: int = 0):
    """The six rectangles on the grid, `margin` units from the top left."""
    for x in COLUMNS_AT:
        yield (margin + x, margin, COLUMN, DOT)
        yield (margin + x, margin + DOT + DOT_GAP, COLUMN, STEM)


def favicon_svg(layout: str = "favicon", stage: str | None = None) -> str:
    side, margin, radius = LAYOUTS[layout]
    mark = ' fill="#fff"' if stage else ""
    rects = "".join(
        f'\n  <rect x="{x}" y="{y}" width="{w}" height="{h}"{mark}/>' for x, y, w, h in grid_rects(margin)
    )
    corners = f' rx="{radius}"' if radius else ""
    square = f'<rect width="{side}" height="{side}"{corners}'
    if not stage:
        behind = f'{square} fill="#fff"/>'
    else:
        art = re.search(r"<svg[^>]*>(.*)</svg>", (STAGE_ART / f"{stage}.svg").read_text(), re.S).group(1)
        behind = (
            f'<clipPath id="square">{square}/></clipPath>\n'
            f'  <g clip-path="url(#square)"><g transform="scale({side / STAGE_SIDE})" fill="none">{art}</g></g>'
        )
    return f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {side} {side}">\n  {behind}{rects}\n</svg>\n'


def _corner_cut(a: float, b: float, c: float, d: float, r: float) -> float:
    """The area of [a, b] x [c, d] outside the circle of radius r about (r, r) and inside [0, r]^2:
    what rounding the top left corner by r takes away there."""
    a, b, c, d = max(a, 0.0), min(b, r), max(c, 0.0), min(d, r)
    if a >= b or c >= d:
        return 0.0

    def edge_at(t: float) -> float:  # the x where the curve is at height t
        return r - math.sqrt(max(r * r - (r - t) ** 2, 0.0))

    def under(x: float) -> float:  # the integral of the curve's height, r - sqrt(r^2 - (x - r)^2)
        u = x - r
        return r * x - (u * math.sqrt(max(r * r - u * u, 0.0)) + r * r * math.asin(max(-1.0, min(1.0, u / r)))) / 2

    x_d, x_c = edge_at(d), edge_at(c)  # the curve falls from r at x = 0 to 0 at x = r
    full = max(0.0, min(b, x_d) - a) * (d - c)
    lo, hi = max(a, x_d), min(b, x_c)
    part = (under(hi) - under(lo)) - c * (hi - lo) if hi > lo else 0.0
    return full + part


def favicon_pixels(size: int, layout: str = "favicon") -> list[bytes]:
    """RGBA rows: the black mark on the white square, each pixel shaded by the exact areas the mark
    and the square cover; outside a rounded corner is clear."""
    side, margin, radius = LAYOUTS[layout]
    scale = size / side
    r = radius * scale
    rects = [(x * scale, y * scale, (x + w) * scale, (y + h) * scale) for x, y, w, h in grid_rects(margin)]
    rows = []
    for py in range(size):
        row = bytearray()
        for px in range(size):
            mark = 0.0
            for x0, y0, x1, y1 in rects:
                ox = min(px + 1, x1) - max(px, x0)
                oy = min(py + 1, y1) - max(py, y0)
                if ox > 0 and oy > 0:
                    mark += ox * oy
            square = 1.0
            if r:
                # Each corner mirrored onto the top left one.
                for fx in (False, True):
                    for fy in (False, True):
                        a, b = (size - px - 1, size - px) if fx else (px, px + 1)
                        c, d = (size - py - 1, size - py) if fy else (py, py + 1)
                        square -= _corner_cut(a, b, c, d, r)
            square = max(square, 0.0)
            mark = min(mark, square)
            value = round(255 * (square - mark) / square) if square else 255
            row += bytes((value, value, value, round(255 * square)))
        rows.append(bytes(row))
    return rows


def _chunk(kind: bytes, data: bytes) -> bytes:
    return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data) & 0xFFFFFFFF)


def encode_png(rows: list[bytes]) -> bytes:
    size = len(rows)
    header = struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0)
    raw = b"".join(b"\x00" + row for row in rows)
    return b"\x89PNG\r\n\x1a\n" + _chunk(b"IHDR", header) + _chunk(b"IDAT", zlib.compress(raw, 9)) + _chunk(b"IEND", b"")


def decode_png(data: bytes) -> list[bytes] | None:
    """RGBA rows of an 8-bit RGBA, non-interlaced PNG; None for any other kind."""
    if not data.startswith(b"\x89PNG\r\n\x1a\n"):
        return None
    pos, idat, header = 8, b"", None
    while pos + 8 <= len(data):
        length, kind = struct.unpack(">I4s", data[pos : pos + 8])
        body = data[pos + 8 : pos + 8 + length]
        if kind == b"IHDR":
            header = struct.unpack(">IIBBBBB", body)
        elif kind == b"IDAT":
            idat += body
        pos += 12 + length
    if not header or header[2:] != (8, 6, 0, 0, 0):
        return None
    width, height = header[0], header[1]
    raw = zlib.decompress(idat)
    stride, rows, prev = width * 4, [], bytearray(width * 4)
    for y in range(height):
        start = y * (stride + 1)
        kind, line = raw[start], bytearray(raw[start + 1 : start + 1 + stride])
        for i in range(stride):
            a = line[i - 4] if i >= 4 else 0
            b = prev[i]
            c = prev[i - 4] if i >= 4 else 0
            if kind == 1:
                line[i] = (line[i] + a) & 0xFF
            elif kind == 2:
                line[i] = (line[i] + b) & 0xFF
            elif kind == 3:
                line[i] = (line[i] + (a + b) // 2) & 0xFF
            elif kind == 4:
                p = a + b - c
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                line[i] = (line[i] + (a if pa <= pb and pa <= pc else b if pb <= pc else c)) & 0xFF
        rows.append(bytes(line))
        prev = line
    return rows


def encode_ico(sizes: list[int]) -> bytes:
    images = [encode_png(favicon_pixels(size)) for size in sizes]
    offset = 6 + 16 * len(images)
    head = struct.pack("<HHH", 0, 1, len(images))
    for size, image in zip(sizes, images):
        head += struct.pack("<BBBBHHII", size % 256, size % 256, 0, 0, 1, 32, len(image), offset)
        offset += len(image)
    return head + b"".join(images)


def decode_ico(data: bytes) -> dict[int, list[bytes] | None] | None:
    if len(data) < 6 or struct.unpack("<HH", data[:4]) != (0, 1):
        return None
    count = struct.unpack("<H", data[4:6])[0]
    frames = {}
    for i in range(count):
        width, _, _, _, _, _, length, offset = struct.unpack("<BBBBHHII", data[6 + 16 * i : 22 + 16 * i])
        frames[width or 256] = decode_png(data[offset : offset + length])
    return frames


# ------------------------------------------------------------------ the check


def _number(text: str | None) -> float | None:
    try:
        return float(text) if text is not None else None
    except ValueError:
        return None


def rects_in(text: str) -> list[tuple[float | None, float | None, float | None, float | None]]:
    """Every rectangle the text draws or lists, with None where a value is not a literal."""
    found = []
    for match in RECT_TAG.finditer(text):
        attrs = {}
        for name, double, single, braced in RECT_ATTR.findall(match.group(1)):
            attrs[name] = _number(double or single or braced)
        # An attribute left out is 0, as SVG reads it; one that is not a literal is None.
        found.append((attrs.get("x", 0.0), attrs.get("y", 0.0), attrs.get("width"), attrs.get("height")))
    for match in RECT_OBJECT.finditer(text):
        found.append(tuple(_number(v) for v in match.groups()))
    return found


def _off(actual: float, want: float) -> bool:
    return abs(actual - want) > TOLERANCE * max(abs(want), 1.0)


def _columns(rects) -> list[tuple]:
    """(x, width, dot y, dot height, stem y, stem height): a dot over a stem of the same width."""
    by_column: dict[tuple, list] = {}
    for x, y, w, h in rects:
        if None in (y, w, h) or not w or w <= 0:
            continue
        key = (None if x is None else round(x, 3), round(w, 3))
        by_column.setdefault(key, []).append((y, h))
    columns = []
    for (x, w), parts in by_column.items():
        parts = sorted(set(parts))
        for dot in parts:
            if abs(dot[1] - w) > 0.25 * w:
                continue
            stems = [s for s in parts if s[0] >= dot[0] + dot[1] - 1e-6 and s[1] > 1.5 * dot[1]]
            if stems:
                stem = min(stems)
                columns.append((x, w, dot[0], dot[1], stem[0], stem[1]))
    return columns


def problems_with(rects) -> tuple[list[str], bool]:
    """What is wrong with each drawing of the mark among `rects`, and whether a whole one is there."""
    problems, whole = [], False
    columns = _columns(rects)
    shapes: dict[tuple, list] = {}
    for column in columns:
        shapes.setdefault(tuple(round(v, 3) for v in column[1:]), []).append(column)
    for (w, dot_y, dot_h, stem_y, stem_h), same in shapes.items():
        measured = {
            "dot height": dot_h / w,
            "gap under the dot": (stem_y - dot_y - dot_h) / w,
            "stem height": stem_h / w,
        }
        xs = sorted(c[0] for c in same if c[0] is not None)
        if len(xs) >= 3:
            whole = True
            gaps = [(b - a - w) / w for a, b in zip(xs, xs[1:])]
            measured["gap between columns"] = max(gaps, key=lambda g: abs(g - 0.5))
        elif xs and len(same) < 3 and all(c[0] is not None for c in same):
            continue  # one or two literal columns are not the mark
        for name, want in RATIOS:
            if name in measured and _off(measured[name], want):
                problems.append(f"{name} {measured[name]:.3f} column widths (the mark's is {want})")
    return problems, whole


def tracked(root: Path) -> list[str]:
    out = subprocess.run(
        ["git", "ls-files", "-z", "--cached", "--others", "--exclude-standard"],
        cwd=root,
        capture_output=True,
        check=True,
    ).stdout
    return sorted({p for p in out.decode().split("\0") if p and (root / p).is_file()})


def load_config(root: Path) -> dict:
    return json.loads((root / ".github" / "iii-mark.json").read_text())


def check(root: Path) -> list[str]:
    config = load_config(root)
    sources = {s["path"]: s["import"] for s in config.get("sources", [])}
    # The check and its tests hold the drifts they catch.
    exclude = config.get("exclude", []) + [".github/scripts/iii_mark.py", ".github/iii-mark.json", "*/test_iii_mark.py"]
    generated = {a["path"] for kind in ("svg", "png", "ico") for a in config.get("favicons", {}).get(kind, [])}
    problems = []

    for path in tracked(root):
        suffix = Path(path).suffix.lower()
        if suffix not in TEXT_SUFFIXES or any(fnmatch.fnmatch(path, glob) for glob in exclude):
            continue
        try:
            text = (root / path).read_text(encoding="utf-8")
        except (UnicodeDecodeError, FileNotFoundError, IsADirectoryError):
            continue
        if LEGACY.search(text):
            problems.append(f"{path}: the drifted iii.dev geometry (933.61 x 1050.31, stems 3 columns tall)")
        found, whole = problems_with(rects_in(text))
        problems += [f"{path}: the iii mark here has its {p}" for p in found]
        if path in sources:
            if not whole:
                problems.append(f"{path}: holds the iii mark's geometry but has no whole mark in literals")
            continue
        # A test reads drawings rather than drawing one; any geometry it holds is checked above.
        if path in generated or suffix not in CODE_SUFFIXES or re.search(r"\.(test|spec)\.[a-z]+$", path):
            continue
        draws = RECT_TAG.search(text) or re.search(r"\brect\(", text)
        if draws and NAMES_THE_MARK.search(text) and not whole:
            imports = IMPORT.findall(text)
            if not any(spec.endswith(token) for spec in imports for token in sources.values()):
                problems.append(
                    f"{path}: draws the iii mark without its geometry; take it from "
                    + " or ".join(sorted(sources) or ["a module listed in .github/iii-mark.json"])
                )

    favicons = config.get("favicons", {})
    for asset in favicons.get("svg", []):
        file = root / asset["path"]
        if not file.exists() or file.read_text() != favicon_svg(asset.get("layout", "favicon"), asset.get("stage")):
            problems.append(f"{asset['path']}: not the favicon iii_mark.py generates")
    for asset in favicons.get("png", []):
        file = root / asset["path"]
        pixels = decode_png(file.read_bytes()) if file.exists() else None
        if pixels != favicon_pixels(asset["size"], asset.get("layout", "favicon")):
            problems.append(f"{asset['path']}: not the {asset['size']}px icon iii_mark.py generates")
    for asset in favicons.get("ico", []):
        file = root / asset["path"]
        frames = decode_ico(file.read_bytes()) if file.exists() else None
        want = {size: favicon_pixels(size) for size in asset["sizes"]}
        if frames != want:
            problems.append(f"{asset['path']}: not the icon iii_mark.py generates ({asset['sizes']} px)")
    return problems


def generate(root: Path) -> list[str]:
    favicons = load_config(root).get("favicons", {})
    written = []
    for asset in favicons.get("svg", []):
        (root / asset["path"]).write_text(favicon_svg(asset.get("layout", "favicon"), asset.get("stage")))
        written.append(asset["path"])
    for asset in favicons.get("png", []):
        (root / asset["path"]).write_bytes(encode_png(favicon_pixels(asset["size"], asset.get("layout", "favicon"))))
        written.append(asset["path"])
    for asset in favicons.get("ico", []):
        (root / asset["path"]).write_bytes(encode_ico(asset["sizes"]))
        written.append(asset["path"])
    return written


def self_test() -> None:
    """The check's own cases, so a change to it cannot let a wrong mark through."""
    design = "".join(f'<rect x="{x}" y="{y}" width="{w}" height="{h}"/>' for x, y, w, h in DESIGN_DOTS + DESIGN_STEMS)
    assert problems_with(rects_in(design)) == ([], True), "the designer's file"
    assert problems_with(rects_in(favicon_svg())) == ([], True), "the favicon"
    assert problems_with(rects_in(favicon_svg("maskable"))) == ([], True), "the maskable icon"
    assert problems_with(rects_in(favicon_svg("tile"))) == ([], True), "the tile"
    grid = [
        {"x": x * DESIGN_SIDE / GRID, "y": y * DESIGN_SIDE / GRID, "w": w * DESIGN_SIDE / GRID, "h": h * DESIGN_SIDE / GRID}
        for x, y, w, h in grid_rects()
    ]
    objects = "".join(f"{{ x: {r['x']:.2f}, y: {r['y']:.2f}, width: {r['w']:.2f}, height: {r['h']:.2f} }}," for r in grid)
    assert problems_with(rects_in(objects)) == ([], True), "the grid as data"
    # The iii.dev drift: stems 3 columns tall.
    drift = "".join(
        f'<rect x="{x}" y="{y}" width="233.4" height="{h}"/>'
        for x in (0, 350.1, 700.2)
        for y, h in ((0, 233.4), (350.1, 700.2))
    )
    assert any("stem height" in p for p in problems_with(rects_in(drift))[0]), "the drift"
    # Columns 1.5 apart on a 16 box; a mapped column (x={x}) with stems 3 tall.
    wide = "".join(f'<rect x="{x}" y="{y}" width="3" height="{h}"/>' for x in (1, 6.5, 12) for y, h in ((2, 3), (6.5, 7.5)))
    assert any("gap between columns" in p for p in problems_with(rects_in(wide))[0]), "wide columns"
    mapped = '<rect x={x} width="4" height="4" /><rect x={x} y={6} width="4" height="12" />'
    assert any("stem height" in p for p in problems_with(rects_in(mapped))[0]), "a mapped column"
    assert problems_with(rects_in('<rect width="48" height="48"/><rect x="4" y="60" width="48" height="10"/>')) == ([], False)
    assert decode_png(encode_png(favicon_pixels(16))) == favicon_pixels(16)
    assert decode_ico(encode_ico([16, 32])) == {16: favicon_pixels(16), 32: favicon_pixels(32)}
    # Two pixels a unit: white to 6, the mark from 6 to 22 (8 of 14), white again.
    row = favicon_pixels(28)[14]
    assert [row[x * 4] for x in (5, 6, 21, 22)] == [255, 0, 0, 255], "the favicon's margin"
    assert [row[x * 4] for x in (9, 10, 11, 12)] == [0, 255, 255, 0], "the gap between columns"
    # The rounded corners: clear at the very corner, opaque mid-edge, and a square of 14 x 14 less
    # (4 - pi) r^2 in all; the tile and the maskable icon keep theirs.
    rows = favicon_pixels(28)
    assert rows[0][3] == 0 and rows[14][3] == 255 and rows[0][14 * 4 + 3] == 255, "the rounded corners"
    covered = sum(row[i] for row in rows for i in range(3, len(row), 4)) / 255
    assert abs(covered - (28 * 28 - (4 - math.pi) * 6 * 6)) < 0.5, "the rounded square's area"
    assert all(row[i] == 255 for layout in ("tile", "maskable") for row in favicon_pixels(28, layout) for i in range(3, len(row), 4))


def main(argv: list[str]) -> int:
    root = Path(subprocess.run(["git", "rev-parse", "--show-toplevel"], capture_output=True, text=True, check=True).stdout.strip())
    command = argv[1] if len(argv) > 1 else "check"
    self_test()
    if command == "generate":
        for path in generate(root):
            print(f"wrote {path}")
        return 0
    if command == "check":
        problems = check(root)
        for problem in problems:
            print(f"::error::{problem}" if "GITHUB_ACTIONS" in os.environ else problem)
        if problems:
            print(f"\n{len(problems)} problem(s). The iii mark: .github/scripts/iii_mark.py; favicons: `python3 .github/scripts/iii_mark.py generate`.")
            return 1
        print("the iii mark: every drawing and favicon matches")
        return 0
    print(__doc__)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv))
