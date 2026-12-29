#!/usr/bin/env python3
"""Build site/places/1/near/: the cities Sun & weather names a location
after, looked up online from this repository (poni_core::places::BASE_URL).

Cities: GeoNames' cities of 15,000 people or more (cities15000), as packed in
the geonamescache Python package, version 3.0.2:

    pip download --no-deps geonamescache==3.0.2
    unzip geonamescache-3.0.2-py3-none-any.whl 'geonamescache/data/*'

GeoNames data is CC BY 4.0 (https://www.geonames.org); every file says so.

    python3 -I tools/make_world_places.py <unzipped>/geonamescache/data

empties site/places/1/ and writes it again, then prints what it holds. The app
never holds the whole list: it asks for the squares around a location and
keeps only the nearest city's name.

  near/<la>_<lo>.txt  the places in the 5-degree square whose south-west
                      corner is la, lo (multiples of 5)

Each file stands alone: UTF-8 lines, fields split by tabs, `#` lines are comments.
  C <ISO code> <country>
  P <name> <search key> <ISO code> <region> <lat> <lng>
C lines run in code order. The search key is left empty when it is the name in
lowercase. P lines run from the most people to the fewest.
"""

import json
import math
import shutil
import sys
import unicodedata
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "site/places/1"
# The squares a location reads, in degrees.
TILE_DEG = 5

# Regions shown beside the country where one country has several places of
# the same name: GeoNames' first-level codes for these four.
REGIONS = {
    "GB": {"ENG": "England", "SCT": "Scotland", "WLS": "Wales", "NIR": "Northern Ireland"},
    "CA": {
        "01": "Alberta", "02": "British Columbia", "03": "Manitoba", "04": "New Brunswick",
        "05": "Newfoundland and Labrador", "07": "Nova Scotia", "08": "Ontario",
        "09": "Prince Edward Island", "10": "Quebec", "11": "Saskatchewan", "12": "Yukon",
        "13": "Northwest Territories", "14": "Nunavut",
    },
    "AU": {
        "01": "Australian Capital Territory", "02": "New South Wales", "03": "Northern Territory",
        "04": "Queensland", "05": "South Australia", "06": "Tasmania", "07": "Victoria",
        "08": "Western Australia",
    },
}

# Letters NFKD doesn't take apart.
SPECIAL = {
    "ß": "ss", "ẞ": "ss", "æ": "ae", "Æ": "ae", "œ": "oe", "Œ": "oe", "ø": "o", "Ø": "o",
    "ł": "l", "Ł": "l", "đ": "d", "Đ": "d", "ð": "d", "Ð": "d", "þ": "th", "Þ": "th",
    "ı": "i", "ħ": "h", "Ħ": "h", "ŀ": "l", "Ŀ": "l", "ŧ": "t", "Ŧ": "t", "ĸ": "k", "ŉ": "n",
}
# Dropped rather than read as a space: "Nar'yan-Mar" -> "naryan mar".
APOSTROPHES = "'’‘ʻʼʿʾ`´"

HEADER = (
    "# Notchera, Sun & weather. Cities: GeoNames (https://www.geonames.org), "
    "CC BY 4.0 (https://creativecommons.org/licenses/by/4.0/). Built by tools/make_world_places.py."
)


def fold(s: str) -> str:
    """Lowercase ASCII words."""
    out = []
    for ch in s:
        if ch in APOSTROPHES:
            continue
        for c in unicodedata.normalize("NFKD", SPECIAL.get(ch, ch)):
            if unicodedata.combining(c):
                continue
            out.append(c.lower() if c.isascii() and c.isalnum() else " ")
    return " ".join("".join(out).split())


def tile(lat: float, lng: float) -> str:
    return f"near/{math.floor(lat / TILE_DEG) * TILE_DEG}_{math.floor(lng / TILE_DEG) * TILE_DEG}"


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    data = Path(sys.argv[1])
    cities = list(json.loads((data / "cities15000.json").read_text(encoding="utf-8")).values())
    countries = json.loads((data / "countries.json").read_text(encoding="utf-8"))
    states = json.loads((data / "us_states.json").read_text(encoding="utf-8"))
    regions = dict(REGIONS, US={k: v["name"] for k, v in states.items()})

    kept = [c for c in cities if c["countrycode"] in countries]
    kept.sort(key=lambda c: (-c["population"], c["geonameid"]))

    files: dict[str, list] = {}
    seen = set()
    for c in kept:
        name = " ".join(c["name"].split())
        key = fold(name)
        region = regions.get(c["countrycode"], {}).get(c["admin1code"], "")
        lat, lng = f"{c['latitude']:.3f}", f"{c['longitude']:.3f}"
        # Two places on one point: the smaller one goes.
        if (lat, lng) in seen:
            continue
        seen.add((lat, lng))
        key = "" if key == name.lower() else key
        files.setdefault(tile(float(lat), float(lng)), []).append((name, key, c["countrycode"], region, lat, lng))

    if OUT.exists():
        shutil.rmtree(OUT)
    (OUT / "near").mkdir(parents=True)
    total = 0
    for name, members in sorted(files.items()):
        lines = [HEADER]
        lines += ["\t".join(["C", cc, countries[cc]["name"]]) for cc in sorted({r[2] for r in members})]
        lines += ["\t".join(["P", *r]) for r in members]
        text = "\n".join(lines) + "\n"
        (OUT / f"{name}.txt").write_text(text, encoding="utf-8", newline="\n")
        total += len(text.encode())
    print(f"{len(seen)} places in {len(files)} squares, {total:,} bytes")


if __name__ == "__main__":
    main()
