"""`agrotwin/water_balance@1`: depletion of the root zone, day by day (FAO-56 water balance).

    depletion[t] = clip(depletion[t-1] + etc[t] - rain[t] - irrigation[t], 0, taw)

Inputs in this order: `etc` (mm/d), `rain` (mm), `irrigation` (mm), `taw` (mm, the total
available water of the root zone). All on a daily axis; the result is in mm and starts at
`initial` (a fraction of `taw`, default 0: the soil at field capacity). A nodata value in any
input makes that pixel nodata from then on, because the balance cannot be carried across it.
"""

import math

from agrotwin import Twin

OP = "agrotwin/water_balance@1"


def balance(etc, rain, irrigation, taw, times, initial=0.0):
    """The depletion raster of each time; `etc` is mm per step (the axis is daily)."""
    cells = len(taw[0])
    depletion = [initial * taw[0][p] for p in range(cells)]
    out = []
    for k in range(len(times)):
        step = []
        for p in range(cells):
            change = etc[k][p] - rain[k][p] - irrigation[k][p]
            depletion[p] = min(max(depletion[p] + change, 0.0), taw[min(k, len(taw) - 1)][p])
            if math.isnan(change) or math.isnan(taw[min(k, len(taw) - 1)][p]):
                depletion[p] = math.nan
            step.append(depletion[p])
        out.append(step)
    return out


def register(tw: Twin):
    """Adds the op to `tw` and returns its builder: `water_balance(etc, rain, irrigation, taw)`."""

    @tw.temporal(OP, units="mm", inputs=4, params=["initial"])
    def water_balance(etc, rain, irrigation, taw, times, initial=0.0):
        return balance(etc, rain, irrigation, taw, times, initial)

    return water_balance
