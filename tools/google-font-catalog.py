"""Rebuild the regular face index from Google Fonts' public metadata and Git tree."""
import json
import re
from pathlib import Path
from urllib.request import urlopen


def fetch(url):
    with urlopen(url, timeout=45) as response:
        return json.load(response)


tree = fetch("https://api.github.com/repos/google/fonts/git/trees/main?recursive=1")
if tree["truncated"]:
    raise RuntimeError("incomplete Google Fonts tree")
families = fetch("https://fonts.google.com/metadata/fonts")["familyMetadataList"]
faces = {}
for entry in tree["tree"]:
    path = entry["path"]
    parts = path.split("/")
    if len(parts) != 3 or parts[0] not in {"ofl", "apache", "ufl"}:
        continue
    filename = parts[2]
    if not filename.endswith(".ttf") or "Italic" in filename or entry["size"] > 16 * 1024**2:
        continue
    if "-" in filename and "-Regular" not in filename and "[" not in filename:
        continue
    if parts[1] not in faces or filename.endswith("-Regular.ttf"):
        faces[parts[1]] = (path, entry["sha"])
dest = Path(__file__).resolve().parents[1] / "src/fonts/google-fonts.tsv"
with dest.open("w", encoding="utf-8") as output:
    print(tree["sha"], file=output)
    for family in sorted(families, key=lambda f: f["family"]):
        name = family["family"]
        key = re.sub("[^a-z0-9]", "", name.lower())
        if key in faces and re.fullmatch(r"[A-Za-z0-9 -]+", name) and "400" in family["fonts"]:
            print(name, *faces[key], sep="\t", file=output)
