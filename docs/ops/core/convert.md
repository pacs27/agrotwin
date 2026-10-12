# Convert units

`core/convert` · raster · Raster calculator (units)

The same layer in other units of the same quantity.

## What it does

Every value is rewritten from the layer's units into `to`, which must measure the same quantity:
`mm` into `m`, `kg` into `t`, `Cel` into `K` (offsets included), `L/ha` into `m3/ha`. The grid,
the times and the catalog variable stay those of the input; only the numbers and the units change.
A pixel with no data stays without data.

Units are UCUM. A conversion between quantities that do not fit (`mm` into `kg`) is refused before
anything runs.

## When to use it

- Before a total, so it comes out in the units it is read in: litres per pixel into `L` or `m3`,
  kilograms into `t`.
- When a step or a formula refuses two layers with the same quantity in different units; the
  message names the `convert` to add.
- A change of quantity (a depth into a volume) is a product with an area, in a Raster calculator,
  not a conversion.

## Inputs

- **layer**: a layer, in any units.

## Settings

- **to**: the UCUM units to convert to, of the same quantity as the layer's (`mm`, `m3/ha`, `Cel`,
  `1`).

## Output

A layer on the input's grid and times, in `to`.

## Example

The product applied on each pixel, in litres, added up over the field:

```yaml
- id: per_pixel_l
  op: core/convert@1
  inputs: [per_pixel]
  params: { to: L }
- id: total
  op: core/zonal_stats@1
  inputs: [per_pixel_l, field]
  params: { stat: sum }
```

## Limits

- It changes units, not quantities: a rate (`mm/d`) does not become a depth (`mm`) here; multiply
  by a duration in a Raster calculator.
