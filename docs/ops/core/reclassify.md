# Reclassify by table

`core/reclassify` · raster · Reclassify by table

Each value replaced by the value of the table row whose range holds it.

## What it does

The table is a list of rows `[min, max, value]`. A value from `min` (included) to `max` (not
included) becomes `value`; `null` as `min` or `max` leaves that end open. Rows must not overlap. A
value no row holds, and a pixel with no data, have no data in the result. The grid and the times
are the input's.

### Versions

- `@1` gives classes without units.
- `@2` adds `units`: the values of the table are in those units, so the result is a rate per
  class (`kg/ha`, `L/ha`, `{seed}/ha`) ready for a prescription. Without `units` it is the same as
  `@1`.

## When to use it

- Ranges of an index or a measure into classes: NDVI below 0.3 is 1, 0.3 to 0.6 is 2, above is 3.
- A variable-rate prescription from a map in one step (`@2`): each class gets its dose.
- A single threshold (1 above, 0 below) is shorter as a comparison in a Raster calculator.

## Inputs

- **layer**: a layer, in any units; the table's `min` and `max` are read in them.

## Settings

- **table**: rows `[min, max, value]`, `min` included and `max` not, `null` for no lowest or
  highest. Rows must not overlap.
- **units** (`@2` only): the UCUM units of the values; no units when not given.

## Output

A layer on the input's grid and times: classes without units (`@1`), or values in `units` (`@2`).

## Example

A nitrogen rate for each of three management zones:

```yaml
- id: rate
  op: core/reclassify@2
  inputs: [zones]
  params:
    units: kg/ha
    table: [[null, 1.5, 120], [1.5, 2.5, 90], [2.5, null, 60]]
```

## Limits

- Leave no gap between rows unless no data is wanted there: a value between two rows has none.
- The ranges are written in the input's units; converting the input changes what they mean.
