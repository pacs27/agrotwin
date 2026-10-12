# Datetime

`core/date` · sources · settings

A date set once and wired into the settings of other steps (`{from: <id>}`).

## What it does

It holds one date, `value`, as an instant (`2026-04-01`, `2026-04-01T06:00:00Z`) or a time before
now (`now`, `now-P30D`). Any setting of any other step can be written as `{from: <id>}` instead of
a value, and then reads this date. Before a step is checked the engine puts the date in place of
the wire, so the step checks it as if it had been written there.

An instant is read in any ISO 8601 spelling and written as `YYYY-MM-DDTHH:MM:SSZ` in UTC. It
computes nothing and leaves no result of its own.

## When to use it

- The sowing date, the harvest date or the start and end of a season, read by every source and
  model of the twin: satellites, weather, crop models. Change it here and the whole twin follows.
- A window that moves with the day it is run: `now-P30D` for the last 30 days.

## Inputs

None.

## Settings

- **value**: the date: an ISO 8601 date or date-time, `now`, or `now-` followed by an ISO 8601
  duration.

## Output

No layer: its date, in the settings wired to it.

## Example

The season set once, read by a weather source:

```yaml
- { id: sowing, op: core/date@1, params: { value: "2025-12-01" } }
- { id: harvest, op: core/date@1, params: { value: "2026-06-30" } }
- id: tmin
  op: openmeteo/tmin@1
  inputs: [field]
  params: { start: { from: sowing }, end: { from: harvest } }
```

## Limits

- A date without a time is midnight UTC of that day.
- A setting that takes only fixed dates (not times before now) refuses `now-...` with its own
  message.
