# Drone photos

`drone/images` · drone · your own flight

Reads a folder of a drone flight's photographs: a point on the map where each capture was taken.

## What it does

Lists every JPEG and TIFF in the folder (not its sub-folders) and reads what the camera wrote in
each: where it was taken (DJI's XMP, or the EXIF GPS tags of any other camera), its band, its
camera's calibration and, for a multispectral camera, its sensor's reading of the light.
Photographs taken at once (one per band of a multispectral head) are one capture, grouped by
DJI's `CaptureUUID`, else by the time they were taken.

Nothing is computed yet: the result is a shape (the captures, as points) that carries the
photographs on to the next steps. The metadata is read once per folder and kept; a photograph
added or changed makes it read again.

## When to use it

- The first step of every drone map: put drone/align@1 after it, and drone/reflectance@1 before
  that for a multispectral camera.
- A Mavic 3M's card holds RGB and multispectral photographs: read them with two nodes
  (`bands: [rgb]` and `bands: [green, red, red_edge, nir]`), each aligned on its own.

## Settings

- **folder**: the folder of the photographs: absolute, `~/…`, or inside your agrotwin folder.
- **bands** (all by default): which bands to read: `rgb`, `blue`, `green`, `red`, `red_edge`,
  `nir`, `gray`.

## Output

A shape of points, one per capture, with the photographs inside it.

## Example

```yaml
- id: photos
  op: drone/images@1
  params: { folder: ~/agrotwin/flights/2026-06-12, bands: [green, red, red_edge, nir] }
```

## Limits

- Photographs with no GPS position are left out.
- Thermal photographs (DJI's R-JPEG) are not read yet.

## References

- [DJI Mavic 3M Image Processing Guide](https://dl.djicdn.com/downloads/DJI_Mavic_3_Enterprise/20230829/Mavic_3M_Image_Processing_Guide_EN.pdf)
- [DJI P4 Multispectral Image Processing Guide](https://dl.djicdn.com/downloads/p4-multispectral/20200717/P4_Multispectral_Image_Processing_Guide_EN.pdf)
