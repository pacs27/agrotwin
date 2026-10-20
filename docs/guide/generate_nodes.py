"""Writes docs/guide/04-nodes.md: the steps a twin can use, by sector, from `agrotwin ops`.

    AGROTWIN_HOME=$(mktemp -d) agrotwin ops | python3 docs/guide/generate_nodes.py > docs/guide/04-nodes.md

(`just guide` does it.) A clean AGROTWIN_HOME keeps the user's own flows and plugins out of it.
"""

import re
import sys

INTRO = """# The steps you can use

Every box in the palette is a **step** (an *op* in the files). This page lists all of them,
sector by sector, the same sectors the palette uses. It is made from the engine itself
(`agrotwin ops`), so it never says a step exists when it does not.

## How to read it

- Each line is the step's name in the palette, its id (`namespace/name@version`) and what it
  does in one sentence.
- When a step has several versions, the newest is listed and the older ones are named after it.
  Old versions stay so that twins written long ago still run; build new twins with the newest.
- For the whole page of a step (inputs, settings, outputs, an example) click its ⓘ in the
  editor, or run `agrotwin ops <id>` in a terminal.
- The editor's palette search finds a step by words in its name, sector or description.

## Which step do I want?

- **A satellite picture of my field:** Sentinel-2 (`sentinel2/l2a`) for 10 m optical images,
  Sentinel-1 RTC for radar through clouds, Landsat, HLS or MODIS for longer or thermal records.
- **An index such as NDVI:** Spectral index (`core/spectral_index`) on two Sentinel-2 bands, or
  Raster calculator (`core/expr`) for any formula you write.
- **One number per image or per zone:** Zonal statistics (`core/zonal_stats`).
- **One number per week or month:** Statistics per period (`core/period_stats`).
- **Weather:** Open-Meteo (`openmeteo/daily`) or NASA POWER (`nasapower/daily`); CHIRPS for rain.
- **Soil and terrain:** SoilGrids, Copernicus DEM, then Slope, Aspect or the Wetness index.
- **Management zones:** K-means clustering (`core/management_zones`), then Reclassify by table
  (`core/reclassify`) to give each zone a rate.
- **Count things:** Local maxima (`core/peaks`) and Zonal statistics with `sum`.
- **Your own formula, in Python:** Python (`code/python`) inside the twin, or your own function
  in the palette (see [Plugins](06-plugins.md)).
- **A number or date to reuse in many places:** Number, Datetime or Enum, wired into any
  setting with `{from: <id>}`.

## One step, one job

Steps are deliberately small. Counting trees is not one step: it is the aerial photo, a crown
index, smoothing, local maxima and a zonal sum. When a chain is worth reusing, it becomes a
**flow** (see [Key concepts](02-concepts.md)); the flows that ship with agrotwin are in the
*Flows* sector below.
"""

SENTENCE = re.compile(r"^(.+?[.!?])(\s|$)")


def first_sentence(text: str, most: int = 170) -> str:
    text = " ".join(text.split())
    m = SENTENCE.match(text)
    out = m.group(1) if m else text
    if len(out) > most:
        out = out[:most].rsplit(" ", 1)[0].rstrip(",;:(") + "…"
    return out


def main() -> None:
    sections: list[tuple[str, str, list[tuple[str, str, str]]]] = []
    for line in sys.stdin.read().splitlines():
        if not line.strip():
            continue
        if not line.startswith(" "):
            name, _, about = line.partition(": ")
            sections.append((name, about, []))
        else:
            ident, _, rest = line.strip().partition(" ")
            title, _, about = rest.strip().partition(": ")
            sections[-1][2].append((ident, title, about))
    print(INTRO.rstrip())
    for name, about, ops in sections:
        if not ops:
            continue
        # Newest version of each op, the older ones named after it.
        by_name: dict[str, list[tuple[int, str, str, str]]] = {}
        order: list[str] = []
        for ident, title, desc in ops:
            base, _, version = ident.partition("@")
            if base not in by_name:
                order.append(base)
            by_name.setdefault(base, []).append((int(version), ident, title, desc))
        print(f"\n## {name}\n")
        print(first_sentence(about, 400) + "\n")
        for base in order:
            versions = sorted(by_name[base], reverse=True)
            _, ident, title, desc = versions[0]
            older = ", ".join(f"@{v[0]}" for v in versions[1:])
            tail = f" (older: {older})" if older else ""
            print(f"- **{title}** · `{ident}`{tail}: {first_sentence(desc)}")
    print()


if __name__ == "__main__":
    main()
