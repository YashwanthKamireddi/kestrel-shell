"""Builds kestrel's text faces in assets/fonts from Inter 4.1's hinted static cuts (OFL-1.1, no
Reserved Font Name; assets/fonts/LICENSE-inter): the cuts kestrel draws with (DESIGN-SYSTEM
§1.1, §1.7: text 400 and 600, display 400, and the lock's clock at 600 (lock v2, 2026-12-19; Light 300 before), each

- renamed `kestrel Inter` / `kestrel Inter Display`, so the system's own Inter (inter-font,
  36 cuts) never stands in for them: a weight kestrel does not have would otherwise match an
  installed cut of the same family (as `kestrel Icons` is named);
- with `cv05` (l with a tail) and `cv08` (I with serifs) always on (`freeze`): no run has to
  ask, and no other font (a fallback, the mono face) is ever shaped with those tags (character
  variants mean something different in every font).

    d=$(mktemp -d); curl -sLo $d/inter.zip https://github.com/rsms/inter/releases/download/v4.1/Inter-4.1.zip
    unzip -q -d $d $d/inter.zip 'extras/ttf/*' LICENSE.txt
    uvx --from fonttools python -I tools/fonts/build.py $d/extras/ttf assets/fonts
    cp $d/LICENSE.txt assets/fonts/LICENSE-inter
"""
import os
import sys

from fontTools.ttLib import TTFont

CUTS = ["Inter-Regular", "Inter-SemiBold", "InterDisplay-Regular", "InterDisplay-SemiBold"]
FROZEN = ("cv05", "cv08")


def freeze(font, tags):
    """`tags`' lookups made part of `calt`, a feature every shaper applies by default, in every
    script and language that has them. A shaper applies one stage's lookups in their order in
    the font, so the text is shaped exactly as the original with `tags` on: the contextual
    rules before them (`calt`'s case-sensitive punctuation after a capital) still see the base
    glyphs, and kerning sees the substitutes. Remapping only the character map (pyftfeatfreeze's
    way) drew `I(` with the lower-case parenthesis, the rule keyed on `I` never seeing `I.1`."""
    gsub = font["GSUB"].table
    records = gsub.FeatureList.FeatureRecord
    lookups = {i for fr in records if fr.FeatureTag in tags for i in fr.Feature.LookupListIndex}
    if not lookups:
        sys.exit(f"{'/'.join(tags)}: not in the font")
    for script in gsub.ScriptList.ScriptRecord:
        systems = [script.Script.DefaultLangSys] + [r.LangSys for r in script.Script.LangSysRecord]
        for ls in filter(None, systems):
            have = {records[i].FeatureTag for i in ls.FeatureIndex}
            if have & set(tags) and "calt" not in have:
                sys.exit(f"{script.ScriptTag}: has {'/'.join(tags)} but no calt to carry them")
    for fr in records:
        if fr.FeatureTag == "calt":
            fr.Feature.LookupListIndex = sorted(set(fr.Feature.LookupListIndex) | lookups)
            fr.Feature.LookupCount = len(fr.Feature.LookupListIndex)


def rename(font):
    """`Inter` → `kestrel Inter` in the family and full names, `kestrelInter` in the PostScript
    and unique names; the copyright, trademark and licence records stay as they are."""
    for r in font["name"].names:
        s = r.toUnicode()
        if r.nameID in (1, 4, 16, 21) and s.startswith("Inter"):
            r.string = "kestrel " + s
        elif r.nameID in (3, 6):
            r.string = s.replace("Inter", "kestrelInter")


src, out = sys.argv[1:3]
for cut in CUTS:
    font = TTFont(os.path.join(src, cut + ".ttf"))
    freeze(font, FROZEN)
    rename(font)
    font.save(os.path.join(out, "kestrel-" + cut + ".ttf"))
