#!/usr/bin/env python3
"""Makes the Inter files build.rs bakes: four static faces from Inter 4.1's
Inter.ttc (SIL OFL 1.1), cut to the characters build.rs rasterises, with the
tabular figures as the default digits (clocks, timers and counters do not
jitter as they change).

    nix build --inputs-from . nixpkgs#inter nixpkgs#python3Packages.fonttools
    python3 subset-inter.py /nix/store/...-inter-4.1/share/fonts/truetype/Inter.ttc
"""
import sys

from fontTools import subset
from fontTools.ttLib import TTCollection

# index in Inter.ttc -> output name
FACES = {0: "Inter-Regular", 6: "Inter-Light", 10: "Inter-Medium", 12: "Inter-SemiBold"}
# build.rs TEXT (DIGITS is a subset of it)
TEXT = " !\"#$%&'()*+,-./0123456789:;<=>?@ABCDEFGHIJKLMNOPQRSTUVWXYZ[\\]^_`abcdefghijklmnopqrstuvwxyz{|}~·•…°←→↑↓–—’“”‹›×✓"


def tabular(font):
    """Point the digits at their `tnum` alternates."""
    gsub = font["GSUB"].table
    alt = {}
    for rec in gsub.FeatureList.FeatureRecord:
        if rec.FeatureTag != "tnum":
            continue
        for li in rec.Feature.LookupListIndex:
            for st in gsub.LookupList.Lookup[li].SubTable:
                alt.update(getattr(st, "mapping", {}))
    for table in font["cmap"].tables:
        for cp, name in list(table.cmap.items()):
            if chr(cp).isdigit() and name in alt:
                table.cmap[cp] = alt[name]


def main():
    ttc = TTCollection(sys.argv[1])
    for i, name in FACES.items():
        font = ttc[i]
        tabular(font)
        opts = subset.Options()
        opts.layout_features = []
        opts.name_IDs = ["*"]
        opts.notdef_outline = True
        opts.hinting = False
        sub = subset.Subsetter(opts)
        sub.populate(text=TEXT)
        sub.subset(font)
        font.save(f"{name}.ttf")


main()
