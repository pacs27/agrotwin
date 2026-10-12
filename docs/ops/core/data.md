# Data

`core/data` · settings · a record or a table set once

A record or a table, written as YAML, JSON or CSV, wired into the params of other steps that take
many values at once.

## What it does

Holds one value, a **record** (names and their values) or a **table** (a list of records, one per
row), and gives it to every param wired from it (`crop: {from: my_maize}`). The step that reads the
param checks it as if it had been written in its box, so an error names the setting it came from.

The value is read from any of three spellings and kept in one, JSON:

- YAML: `preset: maize` on one line and `CCx: 0.9` on the next; a table is a list (`- {date:
  2026-05-01, depth: 30}`).
- JSON: `{"preset": "maize", "CCx": 0.9}`.
- CSV: a header row of names and a row per record, separated by commas or semicolons. A cell that
  is a number is a number; any other is text.

## When to use it

- A record of many parameters for one param: a crop's parameters, a soil's layers, the field's
  management (AquaCrop's `crop`, `soil`, `field`).
- A table of dates and values: an irrigation schedule, a water table as it moves.
- One value shared by several steps: wire it into each.
- For a single date, number or word use Date, Number or Choice.

## Inputs

None.

## Settings

- **value**: the record or the table, as YAML, JSON or CSV.

## Output

No layer: the value, for the params wired from it. Its box shows it in a few words (`maize_gdd +
2`, `3 rows`).

## Example

A crop for AquaCrop and an irrigation schedule as CSV:

```yaml
- id: my_maize
  op: core/data@1
  params:
    value: {preset: maize_gdd, CCx: 0.92, Maturity: 1700}
- id: my_schedule
  op: core/data@1
  params:
    value: "date,depth\n2026-06-01,30\n2026-06-15,30"
- id: crop
  op: aquacrop/model@1
  inputs: [weather.tmin, weather.tmax, weather.rain, weather.et0]
  params:
    crop: {from: my_maize}
    irrigation: schedule
    schedule: {from: my_schedule}
```

## Limits

- Only records and tables: a single number or word is a Number or Choice setting.
- The names inside are checked by the step that reads them, not here.
