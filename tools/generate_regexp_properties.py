"""Build ECMAScript property classes from https://www.unicode.org/Public/17.0.0/ucd/.

Supply the unpacked UCD directory and output file. See LICENSES/Unicode-v3.txt.
"""
from collections import defaultdict
from itertools import groupby
from pathlib import Path
import sys

# Binary properties allowed by ECMAScript (not every UCD property is legal).
BINARY = set("""
ASCII_Hex_Digit Alphabetic Bidi_Control Bidi_Mirrored Case_Ignorable Cased
Changes_When_Casefolded Changes_When_Casemapped Changes_When_Lowercased
Changes_When_NFKC_Casefolded Changes_When_Titlecased Changes_When_Uppercased
Dash Default_Ignorable_Code_Point Deprecated Diacritic Emoji Emoji_Component
Emoji_Modifier Emoji_Modifier_Base Emoji_Presentation Extended_Pictographic
Extender Grapheme_Base Grapheme_Extend Hex_Digit IDS_Binary_Operator
IDS_Trinary_Operator ID_Continue ID_Start Ideographic Join_Control
Logical_Order_Exception Lowercase Math Noncharacter_Code_Point Pattern_Syntax
Pattern_White_Space Quotation_Mark Radical Regional_Indicator Sentence_Terminal
Soft_Dotted Terminal_Punctuation Unified_Ideograph Uppercase Variation_Selector
White_Space XID_Continue XID_Start
""".split())


def records(root, name):
    text = (root / (name + ".txt")).read_text(encoding="utf-8")
    if "17.0" not in text[:1000] or not text.rstrip().endswith("EOF"):
        raise ValueError(f"expected complete Unicode 17 data in {name}")
    for line in text.splitlines():
        line = line.partition("#")[0].strip()
        if line:
            yield [part.strip() for part in line.split(";")]


def ranges(root, name):
    for field, prop, *_ in records(root, name):
        lo, _, hi = field.partition("..")
        yield range(int(lo, 16), int(hi or lo, 16) + 1), prop


def pattern(points):
    # UTF-8 regex backends cannot represent lone surrogates.
    def scalar(n):
        return "\\x{%x}" % n

    result = []
    for _, consecutive in groupby(enumerate(sorted(points.difference(range(0xd800, 0xe000)))),
                                  key=lambda pair: pair[1] - pair[0]):
        first = last = next(consecutive)[1]
        for _, last in consecutive:
            pass
        result.append(scalar(first) if first == last else scalar(first) + "-" + scalar(last))
    return "".join(result)


def generate(root):
    yield "# Unicode 17.0.0 / LICENSES/Unicode-v3.txt / tools/generate_regexp_properties.py"
    binary = defaultdict(set)
    for source in ("DerivedCoreProperties", "PropList", "DerivedNormalizationProps",
                   "extracted/DerivedBinaryProperties", "emoji/emoji-data"):
        for points, name in ranges(root, source):
            if name in BINARY:
                binary[name].update(points)
    if set(binary) != BINARY:
        raise ValueError(f"missing properties {BINARY - set(binary)}")
    for aliases in records(root, "PropertyAliases"):
        if aliases[1] in binary:
            yield " ".join(aliases) + ":" + pattern(binary.pop(aliases[1]))
    if binary:
        raise ValueError(f"missing aliases {binary.keys()}")
    universe = set(range(0x110000))
    categories = defaultdict(set)
    for points, name in ranges(root, "extracted/DerivedGeneralCategory"):
        categories[name].update(points)
        categories[name[0]].update(points)
        if name in ("Lu", "Ll", "Lt"):
            categories["LC"].update(points)
    yield "ASCII:" + pattern(set(range(128)))
    yield "Any:" + pattern(universe)
    yield "Assigned:" + pattern(universe - categories["Cn"])
    aliases = list(records(root, "PropertyValueAliases"))
    for kind, *names in aliases:
        if kind == "gc":
            yield " ".join("gc=" + n for n in names) + ":" + pattern(categories.pop(names[0]))
    if categories:
        raise ValueError("incomplete general category table")
    scripts = defaultdict(set)
    for points, name in ranges(root, "Scripts"):
        scripts[name].update(points)
        universe.difference_update(points)
    scripts["Unknown"] = universe
    explicit = set()
    extensions = defaultdict(set)
    for points, names in ranges(root, "ScriptExtensions"):
        explicit.update(points)
        for name in names.split():
            extensions[name].update(points)
    for kind, *names in aliases:
        if kind == "sc" and names[1] in scripts:
            points = scripts.pop(names[1])
            extra = (points - explicit) | extensions.pop(names[0], set())
            yield " ".join("sc=" + n for n in names) + ":" + pattern(points)
            yield " ".join("scx=" + n for n in names) + ":" + pattern(extra)
    if scripts or extensions:
        raise ValueError("incomplete script table")


if __name__ == "__main__":
    source, output = map(Path, sys.argv[1:])
    output.write_text("\n".join(generate(source)) + "\n", encoding="ascii")
