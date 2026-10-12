# Spectral index

`core/spectral_index` · raster · Raster calculator

NDVI and the other vegetation and water indices, from the bands of an optical satellite.

## What it does

Each connected band is recognised by its variable (`red_reflectance`, `nir_reflectance`...), so
they may come in any order. The index is computed pixel by pixel from surface reflectance:

- `ndvi` (nir - red) / (nir + red): how green and dense the crop is.
- `ndre` (nir08 - rededge1) / (nir08 + rededge1): chlorophyll and nitrogen in a dense crop,
  where NDVI saturates.
- `ndmi` (nir08 - swir16) / (nir08 + swir16): water in the leaves.
- `ndwi` (green - nir) / (green + nir): open water and very wet soil.
- `gndvi` (nir - green) / (nir + green): chlorophyll, from the green band.
- `evi` 2.5 (nir - red) / (nir + 6 red - 7.5 blue + 1): greenness in dense canopies, less
  affected by the air and the soil.
- `savi` 1.5 (nir - red) / (nir + red + 0.5): greenness where the crop is sparse and soil shows.

Where only one near infrared is connected, the narrow one (`nir08`) stands in for the broad one
(`nir`) and the other way round, so the same step works with Landsat, which has only `nir08`.

## When to use it

- Crop vigour, its change over a season, or the input of management zones.
- For a formula that is not in the list, a Raster calculator over the same bands.

## Inputs

- **bands**: the bands the index needs, outputs of a satellite step (`s2.red`, `s2.nir`), as
  surface reflectance. A band the index does not use is refused, and a missing one named.

## Settings

- **index** (required): `ndvi`, `ndre`, `ndmi`, `ndwi`, `gndvi`, `evi` or `savi`.

## Output

A layer of the index, without units, on the bands' grid and at their times (one per image).

## Example

NDVI from the near infrared and red bands of Sentinel-2:

```yaml
- id: s2
  op: sentinel2/l2a@2
  inputs: [field]
  params: { start: "2024-06-15", end: "2024-07-31", cloud_max: 20 }
- id: ndvi
  op: core/spectral_index@1
  inputs: [s2.nir, s2.red]
  params: { index: ndvi }
```

## Limits

- Clouds and their shadows give wrong values; filter the images (`cloud_max`) and take
  Cell statistics over several dates.
- The normalized indices range from -1 to 1, but values that mean healthy or stressed depend on
  the crop, its stage and the sensor.

## References

- Rouse, J. W. et al. (1974). Monitoring vegetation systems in the Great Plains with ERTS (NDVI).
- Gao, B.-C. (1996). NDWI, a normalized difference water index for remote sensing of vegetation
  liquid water from space (the index called `ndmi` here).
- McFeeters, S. K. (1996). The use of the Normalized Difference Water Index (NDWI) in the
  delineation of open water features.
- Gitelson, A. A., Kaufman, Y. J. and Merzlyak, M. N. (1996). Use of a green channel in remote
  sensing of global vegetation from EOS-MODIS (GNDVI).
- Huete, A. R. (1988). A soil-adjusted vegetation index (SAVI).
- Huete, A. et al. (2002). Overview of the radiometric and biophysical performance of the MODIS
  vegetation indices (EVI).
