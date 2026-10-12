# Reflectance

`drone/reflectance` · drone · your own flight

Reads a multispectral camera's photographs as reflectance, not as the levels it stored.

## What it does

For each pixel of each photograph, following DJI's image processing guides:

1. The level above the sensor's black level, as a fraction of the full scale:
   `(I - BlackLevel) / 2^bits`.
2. Times the vignetting correction `1 + k0·r + k1·r² + … + k5·r⁶` (`VignettingData`, `r` the
   distance in pixels from the calibrated optical centre).
3. Per unit of gain and second of exposure: divided by `SensorGain · ExposureTime / 10⁶`.
4. Against the reference NIR sensor: times `SensorGainAdjustment`.
5. With `light: sun`, divided by the sunlight sensor's `Irradiance` for that band and moment.

The guide applies the vignetting before taking off the black level; here it applies to the light
above it, since the black level is an offset of the sensor, not light.

The result is the reflectance times one factor shared by every band: band ratios (NDVI, NDRE,
GNDVI) are the reflectances' own. The correction is applied when the orthophoto reads each
photograph; nothing is written.

## When to use it

- Before drone/align@1, for any multispectral flight whose orthophotos feed an index.
- `light: sun` when the light changed during the flight (clouds); `none` under a steady sky or a
  faulty sunlight sensor.
- Absolute reflectance (to compare with a satellite) needs a calibration panel, not yet here.

## Settings

- **light** (default `sun`): `sun` or `none`.

## Output

The same photographs, marked to be read as reflectance.

## Example

```yaml
- { id: reflectance, op: drone/reflectance@1, inputs: [photos], params: { light: sun } }
```

## Limits

- DJI multispectral cameras (Mavic 3M, P4 Multispectral); other makers write the light in other
  fields.

## References

- [DJI Mavic 3M Image Processing Guide](https://dl.djicdn.com/downloads/DJI_Mavic_3_Enterprise/20230829/Mavic_3M_Image_Processing_Guide_EN.pdf)
