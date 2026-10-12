# PNOA orthophotos

`pnoa/ortho` · sources · PNOA

One colour band (red, green or blue) of Spain's aerial photograph, at 25 cm.

## What it does

Asks the IGN's web map service for the PNOA orthophoto over the field as an RGB image, at most
4096 pixels a side per request (a larger tile is asked coarser), and gives the band `product`
names, warped onto the field's grid. The three bands of a tile come from one request, kept for a
few minutes, so asking for red, green and blue costs one download.

Values are the photograph's levels from 0 (dark) to 255 (bright), not reflectances: they depend
on the flight, the sun and the camera, so thresholds found on one photograph may need adjusting on
another. The layer has no time: it applies at every time.

### Versions

- `@1` gives the latest orthophoto, from the IGN's INSPIRE WMS (25 cm, 15 cm in places).
- `@2` adds `date`: the PNOA flight over the field of that year, or the latest before it, from the
  IGN's WMS of past flights; without `date`, the latest.

## When to use it

- Seeing single plants: tree crowns, gaps, green cover between rows, with a Raster calculator on
  the three bands and Local maxima to count.
- Comparing a plot then and now (`@2`, two dates).
- For change within a season, flights are too far apart: a satellite source fits better.

## Inputs

- **field** (optional): a shape; the layer is on its grid, nodata outside it. Without it, give
  `crs` and `bbox`.

## Settings

- **product** (default `red`): the colour, `red`, `green` or `blue`.
- **date** (`@2` only): when the photograph should be of; a date, a Date setting wired in with
  `{ from: <id> }`, or a time before the run (`now-P1Y`).
- **resolution** (default `0.25m`): the pixel size. Keep it small over small plots; a large area
  at 25 cm is many pixels.
- **crs**, **bbox**: the grid, when there is no field shape.

## Output

A layer of levels from 0 to 255, without units, with no time.

## Example

The three bands of the photograph of a chosen year, for a crown mask:

```yaml
- { id: date, op: core/date@1, params: { value: "2022-06-01" } }
- { id: red, op: pnoa/ortho@2, inputs: [plot], params: { product: red, date: { from: date } } }
- { id: green, op: pnoa/ortho@2, inputs: [plot], params: { product: green, date: { from: date } } }
- { id: blue, op: pnoa/ortho@2, inputs: [plot], params: { product: blue, date: { from: date } } }
```

## Limits

- Spain only (mainland and islands). Outside it the service paints white, it does not fail.
- One flight every two or three years per area, since 2004; before 2019 the pixel is 50 cm.
- Shadows and the time of day of the flight change how dark things look.

## References

- [PNOA, Plan Nacional de Ortofotografía Aérea (IGN)](https://pnoa.ign.es)
- Data from the Instituto Geográfico Nacional of Spain, free (CC BY 4.0, credit the IGN); no key
  or account needed.
