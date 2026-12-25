#!/usr/bin/env python3
"""Splits Iosevka Term into small files, each with the characters it has in the
CSS, so that a browser fetches only those that a page shows:

    scripts/split-font.py OUT DIR

DIR has IosevkaTerm-{Regular,Bold,Italic,BoldItalic}.woff2, and OUT gets the
pieces and iosevka-term.css. Needs fontTools and Brotli.

Only the features that place combining marks are kept. The stylistic variants
are most of the font, and the terminal draws one cell at a time, so ligatures
would never form."""
import sys
from concurrent.futures import ProcessPoolExecutor
from io import BytesIO
from itertools import repeat
from pathlib import Path

from fontTools import subset
from fontTools.ttLib import TTFont

FACES = {
    "Regular": (400, "normal"),
    "Bold": (700, "normal"),
    "Italic": (400, "italic"),
    "BoldItalic": (700, "italic"),
}
# What tends to be on a screen together. A character goes to the first piece
# that lists it, and one that nobody lists to "rest".
PIECES = {
    "latin": "20-7e a0-ff 2010-2027 2030-203a 20ac 2122 2190-2193 2212 fffd",
    "latin-ext": "100-24f 1e00-1eff 2c60-2c7f a720-a7ff ab30-ab6f fb00-fb06",
    "phonetic": "250-36f 1d00-1dff 2c2-2df a700-a71f",
    "greek": "370-3ff 1f00-1fff",
    "cyrillic": "400-52f 1c80-1c8f 2de0-2dff a640-a69f",
    "marks": "2000-20ff 2e00-2e7f",
    "math": "2100-22ff 27c0-27ff 2900-2aff",
    "boxes": "2300-26ff 2b00-2bff 1fb00-1fbff 1cc00-1ceff",
    "icons": "2700-27bf e000-f8ff 1f000-1faff",
    "braille": "2800-28ff",
    "math-letters": "1d400-1d7ff",
    "rest": "0-10ffff",
}


def pieces(chars):
    """Which characters each piece gets."""
    left, out = set(chars), {}
    for name, ranges in PIECES.items():
        want = [[int(x, 16) for x in r.split("-")] for r in ranges.split()]
        out[name] = {c for c in left if any(r[0] <= c <= r[-1] for r in want)}
        left -= out[name]
    return {name: sorted(cs) for name, cs in out.items() if cs}


def unicode_range(chars):
    runs = []
    for c in chars:
        if runs and c == runs[-1][1] + 1:
            runs[-1][1] = c
        else:
            runs.append([c, c])
    return ",".join(f"U+{a:x}" if a == b else f"U+{a:x}-{b:x}" for a, b in runs)


def cut(font, chars):
    """`font` with only these characters. The font itself is used up."""
    o = subset.Options(layout_features=["ccmp", "locl", "mark", "mkmk"])
    s = subset.Subsetter(o)
    s.populate(unicodes=chars)
    s.subset(font)
    return font


def split(src, out, face):
    """Writes the pieces of a face, and returns their CSS."""
    weight, style = FACES[face]
    # Once without what no piece keeps, which is most of the work.
    font = TTFont(src / f"IosevkaTerm-{face}.woff2", recalcTimestamp=False)
    small = BytesIO()
    cut(font, font.getBestCmap()).save(small)
    css = []
    for name, chars in pieces(TTFont(small).getBestCmap()).items():
        file = f"iosevka-term-{face.lower()}-{name}.woff2"
        piece = cut(TTFont(small, recalcTimestamp=False), chars)
        piece.flavor = "woff2"
        piece.save(out / file)
        css.append(
            f'@font-face{{font-family:"Iosevka Term";font-weight:{weight};font-style:{style};'
            f'src:url({file})format("woff2");unicode-range:{unicode_range(chars)}}}\n'
        )
    return "".join(css)


def main(out, src):
    out.mkdir(parents=True, exist_ok=True)
    with ProcessPoolExecutor() as pool:
        css = pool.map(split, repeat(src), repeat(out), FACES)
        note = "/* By scripts/split-font.py. Iosevka is under the SIL Open Font License. */\n"
        (out / "iosevka-term.css").write_text(note + "".join(css))


if __name__ == "__main__":
    main(*map(Path, sys.argv[1:]))
