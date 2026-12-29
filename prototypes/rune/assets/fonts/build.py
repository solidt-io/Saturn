"""Rebuild the four static desktop faces with fontTools from NotoSans.ttf.

Use a distinct family and explicit weights for consistent Rune UI layout
across systems. The window registers these Latin subsets with AppSpec and
uses platform fallback fonts for other scripts.
"""
from pathlib import Path
import sys
from fontTools import subset
from fontTools.ttLib import TTFont
from fontTools.varLib.instancer import instantiateVariableFont

for weight, style in [(400, "Regular"), (500, "Medium"), (600, "SemiBold"), (700, "Bold")]:
    font = TTFont(sys.argv[1], recalcTimestamp=False)
    subsetter = subset.Subsetter()
    subsetter.populate(unicodes=[*range(0x250), *range(0x300, 0x370), *range(0x1E00, 0x2000),
                                *range(0x2000, 0x2070), 0x20AC, 0x2122, 0x2192, 0x2212])
    subsetter.subset(font)
    instantiateVariableFont(font, {"wght":weight, "wdth":100}, inplace=True, updateFontNames=True)
    family = "Saturn Sans"
    face = f"{family} {style}"
    postscript = "SaturnSans-" + style
    names = {1:family, 2:style, 3:postscript, 4:face, 6:postscript, 16:family, 17:style}
    for key, name in names.items():
        font["name"].removeNames(nameID=key)
        font["name"].setName(name, key, 3, 1, 0x409)
    font.save(Path(__file__).with_name(postscript + ".ttf"))
