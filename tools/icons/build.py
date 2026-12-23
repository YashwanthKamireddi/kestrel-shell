"""Builds assets/fonts/kestrel-icons.ttf: Google's Material Symbols Rounded (Apache-2.0), filled,
weight 400, grade -25, cut down to kestrel's icons, and prints the codepoints for src/ui/icon.rs.

map.txt: one line per kestrel icon, `kestrel-name material_name` (any of the ~4,300 names in
fonts.google.com/icons). To add an icon: add a line, rebuild, paste the codepoint into icon.rs.
A mark Material does not have (a brand's logo): `kestrel-name svg:FILE.svg:CODEPOINT`, FILE a
24x24 single-path SVG beside this script (simple-icons' format), CODEPOINT a private-use one no
Material icon uses (so a later Material icon never takes it). It is drawn on Material's grid:
the 24 units fill the 20-unit live area inside the 2-unit margin, as Material's own icons.

    d=$(mktemp -d); u=https://raw.githubusercontent.com/google/material-design-icons/master/variablefont
    f='MaterialSymbolsRounded%5BFILL%2CGRAD%2Copsz%2Cwght%5D'
    curl -sLo $d/msr.ttf $u/$f.ttf; curl -sLo $d/cp.txt $u/$f.codepoints
    uvx --from fonttools python -I tools/icons/build.py $d/msr.ttf $d/cp.txt \\
        tools/icons/map.txt assets/fonts/kestrel-icons.ttf /dev/stdout
"""
import sys
from fontTools import subset
from fontTools.ttLib import TTFont
from fontTools.varLib import instancer

font_path, cp_path, map_path, out, listing = sys.argv[1:6]
cps = dict(line.split() for line in open(cp_path))
pairs = [line.split() for line in open(map_path) if line.strip()]
rows = [(k, int(cps[m], 16)) for k, m in pairs if not m.startswith("svg:")]
marks = [(k, m.split(":")[1], int(m.split(":")[2], 16)) for k, m in pairs if m.startswith("svg:")]

font = TTFont(font_path)
o = subset.Options()
o.layout_features = []  # the glyphs are reached by codepoint, not by ligature
o.name_IDs = ["*"]
o.notdef_outline = True
s = subset.Subsetter(o)
s.populate(unicodes=sorted({c for _, c in rows}))
s.subset(font)
# Filled, the 24 px optical size; regular weight, as the text beside it (W1, Regular 400, once
# text's coverage is corrected: DESIGN-SYSTEM §1.7, §5), and grade -25, Material's own advice
# for a light symbol on a dark surface (it glares; the grade thins it without changing its size).
font = instancer.instantiateVariableFont(font, {"FILL": 1, "wght": 400, "GRAD": -25, "opsz": 24})
for r in font["name"].names:
    if r.nameID in (1, 4, 16):
        r.string = "kestrel Icons"
    elif r.nameID == 6:
        r.string = "kestrelIcons"
    elif r.nameID in (2, 17):
        r.string = "Regular"


def add_mark(font, name, svg_path, cp):
    """`svg_path`'s outline as glyph `name` at `cp`, on Material's 24-unit grid (2 margin)."""
    import os
    import re
    from fontTools.pens.cu2quPen import Cu2QuPen
    from fontTools.pens.transformPen import TransformPen
    from fontTools.pens.ttGlyphPen import TTGlyphPen
    from fontTools.svgLib.path import parse_path

    upm = font["head"].unitsPerEm
    svg = open(os.path.join(os.path.dirname(os.path.abspath(__file__)), svg_path)).read()
    d = re.search(r' d="([^"]+)"', svg).group(1)
    k = upm / 24 * 20 / 24
    pen = TTGlyphPen(None)
    # SVG's y runs down from the top; the font's up from the baseline (the icon's foot).
    parse_path(d, TransformPen(Cu2QuPen(pen, max_err=1.0, reverse_direction=True),
                                (k, 0, 0, -k, upm / 12, upm - upm / 12)))
    glyph = pen.glyph()
    order = font.getGlyphOrder()
    font.setGlyphOrder(order + [name])
    font["glyf"][name] = glyph
    glyph.recalcBounds(font["glyf"])
    font["hmtx"][name] = (upm, glyph.xMin)
    for table in font["cmap"].tables:
        if table.isUnicode():
            table.cmap[cp] = name
    font["maxp"].numGlyphs = len(font.getGlyphOrder())


for k, svg_path, cp in marks:
    add_mark(font, f"mark_{k}", svg_path, cp)
    rows.append((k, cp))
font.save(out)
open(listing, "w").write("".join(f"{k} {c:x}\n" for k, c in rows))
