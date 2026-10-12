# Enum

`core/choice` · sources · settings

A word set once and wired into the settings of other steps (`{from: <id>}`): one of the words they
take.

## What it does

It holds one word, `value`. Any setting of any other step can be written as `{from: <id>}` instead
of a value, and then reads this word. Before a step is checked the engine puts the word in place
of the wire, so the step checks it as if it had been written there: the words it can be are those
of the settings it is wired into, and a word they do not take is their error.

It computes nothing and leaves no result of its own.

## When to use it

- A choice several steps share, or that a user switches between runs: the crop, the soil class,
  the irrigation method. Change it here and every step wired to it follows.

## Inputs

None.

## Settings

- **value**: the word, one of those the wired settings take.

## Output

No layer: its word, in the settings wired to it.

## Example

The crop and the irrigation method, chosen once and read by a crop model:

```yaml
- { id: crop, op: core/choice@1, params: { value: maize_gdd } }
- { id: method, op: core/choice@1, params: { value: refill } }
- { id: refill_below, op: core/number@1, params: { value: 60 } }
- id: max_canopy
  op: aquacrop/fit_canopy@1
  inputs: [weather.tmin, weather.tmax, weather.rain, weather.et0, seen_peak, soil]
  params: { crop: { from: crop }, irrigation: { from: method }, threshold: { from: refill_below } }
```

## Limits

- Wired into settings that take different words, the word must be one that all of them take.
