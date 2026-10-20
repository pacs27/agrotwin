# The steps you can use

Every box in the palette is a **step** (an *op* in the files). This page lists all of them,
sector by sector, the same sectors the palette uses. It is made from the engine itself
(`agrotwin ops`), so it never says a step exists when it does not.

## How to read it

- Each line is the step's name in the palette, its id (`namespace/name@version`) and what it
  does in one sentence.
- When a step has several versions, the newest is listed and the older ones are named after it.
  Old versions stay so that twins written long ago still run; build new twins with the newest.
- For the whole page of a step (inputs, settings, outputs, an example) click its ⓘ in the
  editor, or run `agrotwin ops <id>` in a terminal.
- The editor's palette search finds a step by words in its name, sector or description.

## Which step do I want?

- **A satellite picture of my field:** Sentinel-2 (`sentinel2/l2a`) for 10 m optical images,
  Sentinel-1 RTC for radar through clouds, Landsat, HLS or MODIS for longer or thermal records.
- **An index such as NDVI:** Spectral index (`core/spectral_index`) on two Sentinel-2 bands, or
  Raster calculator (`core/expr`) for any formula you write.
- **One number per image or per zone:** Zonal statistics (`core/zonal_stats`).
- **One number per week or month:** Statistics per period (`core/period_stats`).
- **Weather:** Open-Meteo (`openmeteo/daily`) or NASA POWER (`nasapower/daily`); CHIRPS for rain.
- **Soil and terrain:** SoilGrids, Copernicus DEM, then Slope, Aspect or the Wetness index.
- **Management zones:** K-means clustering (`core/management_zones`), then Reclassify by table
  (`core/reclassify`) to give each zone a rate.
- **Count things:** Local maxima (`core/peaks`) and Zonal statistics with `sum`.
- **Your own formula, in Python:** Python (`code/python`) inside the twin, or your own function
  in the palette (see [Plugins](06-plugins.md)).
- **A number or date to reuse in many places:** Number, Datetime or Enum, wired into any
  setting with `{from: <id>}`.

## One step, one job

Steps are deliberately small. Counting trees is not one step: it is the aerial photo, a crown
index, smoothing, local maxima and a zonal sum. When a chain is worth reusing, it becomes a
**flow** (see [Key concepts](02-concepts.md)); the flows that ship with agrotwin are in the
*Flows* sector below.

## Sources

Where the data come from: satellites, weather services and your own maps, readings and numbers.

- **Create constant raster layer** · `core/const@1`: A number, the same everywhere and at every time.
- **Datetime** · `core/date@1`: A date wired into other nodes' params (`{from: <id>}`).
- **Number** · `core/number@1`: A number wired into other nodes' params (`{from: <id>}`).
- **Enum** · `core/choice@1`: A word wired into other nodes' params (`{from: <id>}`): one of the words they take.
- **Data** · `core/data@1`: A record or a table wired into other nodes' params (`{from: <id>}`): the params that take many values at once.
- **Input layer** · `core/input@1`: Data bound when the graph runs: a grid (`crs`, `resolution`, `bbox`) or points.
- **Webhook** · `http/webhook@1`: Readings posted to the running twin (`agrotwin run`): a points layer, one point per sensor, a step per time.
- **MQTT subscribe** · `mqtt/subscribe@1`: Readings from an MQTT broker, taken while the twin runs (`agrotwin run`): a points layer, one point per sensor, a step per time.
- **CHIRPS** · `chirps/daily@1`: The rain of each day from CHIRPS 2.0 (Climate Hazards Center, UC Santa Barbara), in mm: satellite infrared blended with rain gauges, 0.05° (about 5 km), 50° S to 50° N…
- **Copernicus DEM GLO-30** · `copernicus/dem@2` (older: @1): The elevation (m above the EGM2008 geoid) of the Copernicus DEM GLO-30, a 30 m surface model of the whole Earth, from its 1° tiles found through STAC (Earth Search) on…
- **ECOSTRESS** · `ecostress/v2@1`: An ECOSTRESS Collection 2 tiled product (70 m, thermal, from the International Space Station at varying times of day), found through NASA's CMR-STAC (`LPCLOUD`): land…
- **HLS v2.0** · `hls/v2@2` (older: @1): Every band (surface reflectance) of NASA's Harmonized Landsat Sentinel-2 v2.0 (`HLSL30` and `HLSS30`, 30 m, one grid and one set of bands for both), found through NASA's…
- **Landsat Collection 2 Level-2** · `landsat/c2l2@2` (older: @1): Every band (surface reflectance) and the surface temperature (kelvin) of Landsat 8 and 9 Collection 2 Level-2 scenes found through STAC (Microsoft Planetary Computer…
- **MODIS** · `modis/c61@1`: A MODIS Collection 6.1 product (Terra and Aqua) from STAC (Microsoft Planetary Computer, signed URLs with a free anonymous token), from 2000: 16-day vegetation indices…
- **NASA POWER** · `nasapower/daily@2` (older: @1): Daily agro-meteorology from NASA POWER's daily point API (community AG, no key) at the centre of the field, from 1981-01-01 to a few days ago, on a coarse grid (MERRA-2…
- **Reference ET (ET0)** · `openmeteo/et0@1`: Daily FAO-56 reference evapotranspiration from Open-Meteo, at the field.
- **Rain** · `openmeteo/rain@1`: Daily precipitation from Open-Meteo, at the field.
- **Max temperature** · `openmeteo/tmax@1`: Daily maximum air temperature at 2 m from Open-Meteo, at the field.
- **Min temperature** · `openmeteo/tmin@1`: Daily minimum air temperature at 2 m from Open-Meteo, at the field.
- **PNOA-LiDAR** · `pnoa/lidar@1`: Rasters the IGN derives from Spain's PNOA-LiDAR point clouds, from its WCS (no key): the height of the vegetation or of the buildings above the ground (normalized…
- **PNOA orthophotos** · `pnoa/ortho@2` (older: @1): A colour band of a PNOA orthophoto, Spain's aerial photographs (25 cm, 50 cm before 2019), from the IGN's WMS (no key): the latest, or with `date` the flight over the…
- **Sentinel-1 RTC** · `sentinel1/rtc@1`: Sentinel-1 radar backscatter, radiometrically terrain corrected (gamma naught, linear power, 10 m), from STAC (Microsoft Planetary Computer `sentinel-1-rtc`, signed URLs…
- **Sentinel-2** · `sentinel2/l2a@2` (older: @1): Every band (surface reflectance) of Sentinel-2 L2A scenes found through STAC (Earth Search), one output each, one time per day of acquisition; clouds, their shadows and…
- **NDVI** · `sentinel2/ndvi@1`: NDVI from Sentinel-2 L2A scenes found through STAC (Earth Search), one time per day of acquisition; clouds, their shadows and cirrus are nodata.
- **SoilGrids 2.0** · `soilgrids/texture@1`: The sand, silt or clay of the soil, in % of the fine earth, as ISRIC's SoilGrids 2.0 maps it at 250 m over the whole world (CC BY 4.0), averaged over a span of depths.
- **Open-Meteo** · `openmeteo/daily@1`: Daily weather from Open-Meteo at the field, one output per variable: `et0` (FAO-56 reference evapotranspiration, mm/d), `rain` (mm), `tmax` and `tmin` (air at 2 m, °C).

## Vector

Shapes and points: your fields and parts of them, and readings at points.

- **Sample raster values** · `core/sample@1`: A grid read at the places of a points layer (`[layer, at]`).
- **Clean yield data** · `core/clean@1`: A yield monitor's points with the headland and the outliers set to nodata.
- **Remove outliers** · `core/outliers@1`: The values of points or a map with those beyond Tukey's fences (more than `k` interquartile ranges below the first quartile or above the third, over the whole layer) set…
- **Polygons** · `core/shape@1`: A shape (polygons with no values) given as GeoJSON in WGS 84; its geometry is in its spec.
- **Union** · `core/union@1`: The union of two or more shapes (GEOS).
- **Intersection** · `core/intersection@1`: The intersection of two shapes (GEOS); an error when they do not overlap.
- **Difference** · `core/difference@1`: The first shape minus the second (GEOS).
- **Buffer** · `core/buffer@1`: The shape grown by `distance` (shrunk when negative, areas only), in metres in its UTM zone (GEOS); lines and points grow into areas around them.
- **Symmetrical difference** · `core/sym_difference@1`: The parts of two shapes that only one of them covers (GEOS).
- **Convex hull** · `core/convex_hull@1`: The convex hull of a shape: areas, lines or points (GEOS).
- **Simplify** · `core/simplify@1`: The shape simplified by Douglas-Peucker without breaking its topology, `tolerance` in metres in its UTM zone (GEOS).
- **Bounding boxes** · `core/envelope@1`: The bounding box of a shape (areas, lines or points), north up in its UTM zone (GEOS).
- **Delete holes** · `core/fill_holes@1`: The shape without its interior rings.
- **Points** · `core/points@1`: Points (places with no values) given as GeoJSON in WGS 84; their geometry is in the spec.
- **Lines** · `core/lines@1`: Lines (with no values) given as GeoJSON in WGS 84; their geometry is in the spec.
- **Centroids** · `core/centroids@1`: The centroid of each polygon, line or point of a shape, measured in its UTM zone (GEOS); points.
- **Polygons to lines** · `core/polygons_to_lines@1`: Every ring of an area (outer and holes) as a line.
- **Lines to polygons** · `core/lines_to_polygons@1`: Every line closed into a polygon (its last position joined to its first); each needs 3 corners.

## Raster

Maps made of small squares (pixels), a value in each.

- **Smooth** · `core/focal_mean@1`: The mean of a square window around each pixel.
- **Add** · `core/add@1`: The sum of two layers of the same quantity.
- **Multiply** · `core/mul@1`: The product of two layers; units multiply.
- **Convert units** · `core/convert@1`: The same layer in other units of the same quantity.
- **Raster calculator** · `core/expr@1`: A formula over its inputs, named by node id; units are checked.
- **Conditional (if / then)** · `core/where@1`: Per pixel, `then` where `condition` is 1 and `else` where it is 0.
- **Spectral index** · `core/spectral_index@1`: A normalized index of the bands connected (surface reflectance, any order, each found by its variable): `ndvi` (nir - red) / (nir + red), `ndre` (nir08 - rededge1) /…
- **Clamp** · `core/clip@1`: The layer limited to `min` and/or `max`, in its units.
- **Zonal statistics** · `core/aggregate@1`: A statistic per zone (`dim: space`, inputs `[values, zones]`: zones a label layer, or a shape as one zone) or per period (`dim: time`, input `[values]`).
- **Resample time** · `core/resample@2` (older: @1): As `core/resample@1`, also filling the steps between the input's.
- **Cell statistics** · `core/composite@1`: One raster with no time out of every step of the input: each pixel the statistic of its values that are not nodata, nodata where it has none (a cloud-free composite).
- **Persistence** · `core/persist@1`: 1 where the input has held (neither 0 nor nodata) at every step for at least `for`, 0 where it holds or held for less, nodata where it is.
- **Hysteresis switch** · `core/latch@1`: 1 from the step the value reaches `set` until the step it reaches `reset`, 0 until then and after (it starts at 0): `set` above `reset` switches on high values, below it…
- **Change detection** · `core/changed@1`: 1 where the value differs by at least `by` (any change when not given) from the value it last counted (the first one, or the last that counted as a change), 0 elsewhere…
- **Monthly values** · `core/by_month@1`: A value for each month of the year (`values`, January first, in `units`) at each step of the input, by the step's month (UTC); nodata where the input is.
- **Filter by date** · `core/between@1`: The steps of the input from `start` to `end`, both included (either may be left out), with the input's values and units; the other steps are dropped.
- **Cumulative sum** · `core/running_total@1`: At each step, the sum of the input's values at that step and at every one before it, pixel by pixel, in the input's units; a nodata step is nodata and adds nothing.
- **Align rasters** · `core/regrid@1`: The layer on another grid of the same CRS: a template's (`[layer, template]`) or the one `resolution` and `bbox` give.
- **IDW interpolation** · `core/on@2` (older: @1): Points on a grid of any CRS (`[points, template]`), or a per-zone result back on the grid of its zones (`[per_zone, zones]`, no params; core/zones_to_map@1 does only…
- **Rasterize zone values** · `core/zones_to_map@1`: A per-zone result back on the grid of its zones (`[per_zone, zones]`): each pixel the value of its zone, nodata where there is no zone or the zone has no value.
- **Warp (reproject)** · `core/reproject@1`: The layer on a grid of another CRS: a template's (`[layer, template]`) or the one `crs`, `resolution` and `bbox` give.
- **Clip raster by mask layer** · `core/mask@1`: A layer on a grid with the pixels whose centre is outside a shape (`[layer, shape]`) set to nodata; points outside it are nodata too.
- **Rasterize** · `core/rasterize@1`: Each polygon of a shape (`[layer, shape]`) painted with its own value on the grid of the layer (a pixel takes the polygon its centre is in, a later polygon over an…
- **K-means clustering** · `core/management_zones@1`: Pixels grouped into `n` zones by k-means over the inputs; zone 1 is where they are lowest.
- **Reclassify by table** · `core/reclassify@2` (older: @1): As `core/reclassify@1`, the values in `units`: each value replaced by the `value` of the row whose `[min, max)` holds it; nodata where no row does.
- **Focal statistics** · `core/focal@1`: A statistic of the square window around each pixel, over the pixels that are not nodata.
- **Local maxima** · `core/peaks@1`: 1 at each pixel that is the highest within `radius` (a disc; 1 is the 8 neighbours) and not below `min`, 0 elsewhere, nodata where the input is; a flat top (equal pixels…
- **Trial strips** · `core/strips@1`: Strips `width` wide running along `heading` over the grid of the input, each taking the next of `rates` in turn, counted from the grid's south-west corner (the strip of…
- **Clump** · `core/regions@1`: Each patch of edge-connected pixels (or corner-connected, with `touch: corners`) equal to `value` numbered 1, 2, … in reading order of its first pixel, the patches…
- **Percentile rank** · `core/percent_rank@1`: Each pixel's percent rank among every pixel of the map that is not nodata: the share of them below it plus half the share equal to it, 0 to 100 (`%`); nodata stays…
- **Clump centroids** · `core/region_centres@1`: 1 at one pixel of each region (the pixels holding one number, as `core/regions@1` numbers them): the one nearest the mean position of its pixels, so inside the region…
- **Fill nodata** · `core/fill_nodata@1`: Nodata pixels filled by inverse distance weighting (power 2) of the valid pixels within `radius`; the others unchanged.
- **Slope** · `core/slope@2` (older: @1): As `core/slope@1`, in `units`: rise over run in percent (`%`, 10 % is 1 m up every 10 m along the ground) or degrees (`deg`); by Horn's method (gdaldem); nodata at the…
- **Aspect** · `core/aspect@1`: The aspect of an elevation raster in degrees clockwise from north, by Horn's method (gdaldem); nodata where flat and at the edges.
- **Hillshade** · `core/hillshade@1`: The hillshade of an elevation raster, 0 (dark) to 255 (lit), as gdaldem computes it.
- **Ruggedness index** · `core/ruggedness@1`: Riley's terrain ruggedness index: the root of the summed squared differences to the 8 neighbours, in the input's units.
- **Sediment transport index** · `terrain/erosion@1`: (n + 1)(sca / 22.13)^n (sin(slope) / 0.0896)^m, n = `sca_exponent`, m = `slope_exponent` (adapted from whitebox `sediment_transport_index`).
- **Depth in sink** · `terrain/ponding@1`: The depression-filled DEM (Wang and Liu priority flood) minus the DEM, m.
- **D8 flow accumulation** · `terrain/upslope_area@1`: The D8 contributing area of the breached DEM (whitebox `flow_accum_full_workflow`): m² (`as: area`), pixels (`cells`) or m² per metre of width (`per_width`, the specific…
- **Wetness index** · `terrain/wetness@1`: ln(sca / tan(slope)), sca the D8 specific catchment area of the breached DEM, tan(slope) at least 0.001 (adapted from whitebox `wetness_index`).
- **Zonal statistics** · `core/zonal_stats@1`: A statistic of the values in each zone (`[values, zones]`: zones a label layer, or a shape as one zone).
- **Statistics per period** · `core/period_stats@1`: A statistic of the steps in each period `to` (an ISO 8601 duration), pixel by pixel.
- **Interpolation** · `core/interpolate@1`: Points on a grid of any CRS, by `method` (`idw` inverse distance weighting, `nearest`, `kriging`): a template's (`[points, template]`) or the one `resolution` and `bbox`…

## Flows

Whole flows that work as one step, like counting the trees of a field: connect your field and set a few numbers.

- **Count trees** · `agrotwin/count_trees@1`: How many trees a field has, counted on the PNOA aerial photograph (Spain).
- **Sown crops** · `agrotwin/sown_crops@1`: What was sown in each zone of an area this season (winter, summer or none), from its Sentinel-2 NDVI history.

## Functions

Your own code on maps, points and shapes: Python written in the twin (it runs sealed off from your computer, so it can be shared), and your own functions installed in ~/agrotwin/functions (GDAL and anything else; a shared twin only names them).

- **Python** · `code/python@1`: Python written in the twin, run in the operating system's sandbox (no network, no files written, no home folder or environment read, no program started): the body of a…

## AquaCrop

FAO's AquaCrop crop model: grow the crop day by day from the weather, the soil and the water it gets, calibrate it to what the satellite sees, and name the soil by its texture.

- **Calibrate canopy (AquaCrop)** · `aquacrop/fit_canopy@1`: The crop's maximum canopy cover (CCx, %) with which AquaCrop's canopy peaks, pixel by pixel, at the cover seen from space.
- **AquaCrop output** · `aquacrop/model_output@1`: One variable of FAO's AquaCrop crop model, day by day: what an output of the AquaCrop node is.
- **Crop model (AquaCrop)** · `aquacrop/season@2` (older: @1): The crop's canopy, biomass, yield or irrigation day by day over the season, grown by FAO's AquaCrop from the weather, and pixel by pixel from the soil and the vigour of…
- **USDA soil texture class** · `aquacrop/texture_class@1`: The USDA texture class of the soil (1 sand to 12 clay) from its sand, silt and clay in %.
- **AquaCrop** · `aquacrop/model@1`: FAO's AquaCrop crop model: the crop's canopy, biomass and yield, and where its water went, day by day from the weather, the crop, the soil and how it is managed.

## EPANET

Pressurized water networks with EPANET: draw the pipes or paste an .inp, and read the pressure at each node and the flow in each pipe.

- **EPANET file** · `epanet/inp@1`: Reads a network written for EPANET (an .inp file), drawn on the map from its coordinates.
- **Network links** · `epanet/links@1`: Solves a water network with EPANET: the flow, water speed or head loss in each pipe.
- **Pipe network** · `epanet/network@1`: Makes a water network from pipes drawn as lines, the sources that feed it and the outlets that draw from it.
- **Network nodes** · `epanet/nodes@1`: Solves a water network with EPANET: the pressure, head or water drawn at each node.

## Earth Engine

Google Earth Engine's public catalog, read with your own Earth Engine account: reanalyses, rain, evapotranspiration and any other image collection.

- **Earth Engine image** · `gee/image@1`: One band of a Google Earth Engine image collection over the field, read through Earth Engine's REST API with the user's own account, one time per day there is an image…

## Copernicus Data Space

Satellite images from the Copernicus Data Space Ecosystem, read with your own Copernicus account.

- **Sentinel-2 (Copernicus)** · `cdse/sentinel2@1`: A band (surface reflectance) or a spectral index of Sentinel-2 L2A from the Copernicus Data Space Ecosystem's Sentinel Hub API, one time per day of acquisition; clouds…

## SIGPAC

Spain's register of farm parcels: enclosures by reference or over an area, and the crops declared for the CAP.

- **Declared crops (SIGPAC)** · `sigpac/declared_crops@1`: The parts of enclosures over an area declared for the CAP this campaign, of one crop or any, as a shape.
- **Declared irrigation (SIGPAC)** · `sigpac/declared_irrigation@1`: Whether what was declared for the CAP this campaign at each pixel of an area is irrigated (1) or rainfed (0).
- **Declared products (SIGPAC)** · `sigpac/declared_products@1`: The product declared for the CAP this campaign at each pixel of an area, as SIGPAC's code.
- **SIGPAC enclosure** · `sigpac/recinto@1`: An enclosure of SIGPAC by its reference, or every enclosure of a parcel, as a shape.
- **SIGPAC enclosures** · `sigpac/recintos@1`: Every SIGPAC enclosure that overlaps an area, as a shape.

## EU crop maps

The crop each pixel of the EU grew in 2018 and 2022, mapped by the JRC.

- **EU crop map** · `eucropmap/crops@1`: The crop class of each pixel in the JRC's EUCROPMAP of `year` (2018: d'Andrimont et al.

## Drone

A drone flight's photographs, RGB or multispectral, into maps: aligned, as reflectance, a surface model and orthophotos.

- **Align photos** · `drone/align@1`: Works out where each photograph was taken from and how its camera sees, from what the photographs share (structure from motion).
- **Drone photos** · `drone/images@1`: Reads a folder of a drone flight's photographs: a point on the map where each was taken.
- **Orthophoto** · `drone/orthophoto@1`: One band of the aligned photographs as a map: an orthophoto.
- **Reflectance** · `drone/reflectance@1`: Reads a multispectral camera's photographs as reflectance, not as the levels it stored.
- **Surface model** · `drone/surface@1`: The height of the surface (ground, crops, trees) from the points the aligned photographs saw.

## Whitebox

Tools of WhiteboxTools: terrain, flow paths, surface models, filters, radar speckle and classes, each a raster in and a raster out.

- **Average upslope flow path length** · `whitebox/average_upslope_flowpath_length@1`: The mean length of the paths water runs before reaching each pixel, in metres.
- **Clump** · `whitebox/clump@1`: Numbers each patch of touching pixels of one value.
- **Convergence index** · `whitebox/convergence_index@1`: Whether the slopes around each pixel point towards it (valleys, down to -100) or away from it (ridges, up to 100).
- **Deviation from mean elevation** · `whitebox/deviation_from_mean_elevation@1`: How many standard deviations each pixel is above or below the mean ground of its window.
- **Diversity filter** · `whitebox/diversity_filter@1`: How many different values each pixel's window holds.
- **Downslope index** · `whitebox/downslope_index@1`: How steeply water falls a given drop downhill from each pixel (Hjerdt et al.
- **Edge density** · `whitebox/edge_density@1`: The share of the pixels of its window where the slope breaks.
- **Elevation percentile** · `whitebox/elevation_percentile@1`: The share of the pixels of its window that are lower than each pixel, in percent.
- **Enhanced Lee filter** · `whitebox/enhanced_lee_filter@1`: The enhanced Lee speckle filter for radar backscatter.
- **Distance to cells** · `whitebox/euclidean_distance@1`: The distance from each pixel to the nearest pixel that is not 0, in metres.
- **Exposure to wind** · `whitebox/exposure_towards_wind_flux@1`: How exposed each pixel is to a wind from a direction, given its slope and the ground upwind.
- **Gaussian filter** · `whitebox/gaussian_filter@1`: A weighted mean of each pixel's neighbourhood, nearer pixels weighing more.
- **Generalize classes** · `whitebox/generalize_classified_raster@1`: Merges patches smaller than a number of pixels into a neighbour.
- **Horizon angle** · `whitebox/horizon_angle@1`: How high the horizon rises from each pixel in a direction, in degrees (negative when the ground falls away).
- **Lee filter** · `whitebox/lee_filter@1`: Lee's speckle filter for radar backscatter.
- **Majority filter** · `whitebox/majority_filter@1`: The commonest class of each pixel's window: smooths a map of classes.
- **Map off-terrain objects** · `whitebox/map_off_terrain_objects@1`: A surface model cut into patches at edges steeper than a slope, each numbered.
- **Longest upslope flow path** · `whitebox/max_upslope_flowpath_length@1`: The longest path water runs before reaching each pixel, in metres.
- **Median filter** · `whitebox/median_filter@1`: The median of each pixel's window: smooths noise and keeps edges.
- **Otsu threshold** · `whitebox/otsu_thresholding@1`: Splits a raster in two (0 and 1) at the threshold that best separates its values.
- **Percentile filter** · `whitebox/percentile_filter@1`: The share of each pixel's window that is lower than the pixel, in percent.
- **Range filter** · `whitebox/range_filter@1`: The highest minus the lowest value of each pixel's window.
- **Refined Lee filter** · `whitebox/refined_lee_filter@1`: The refined Lee speckle filter for radar backscatter, which keeps edges.
- **Relative aspect** · `whitebox/relative_aspect@1`: The angle between the way each slope faces and a direction, from 0 (facing it) to 180 degrees.
- **Relative topographic position** · `whitebox/relative_topographic_position@1`: Where each pixel sits against the mean ground of its window: -1 at its lowest, 0 at the mean, 1 at its highest.
- **Remove off-terrain objects** · `whitebox/remove_off_terrain_objects@1`: The ground under a surface model: trees and buildings taken out and filled from around them.
- **Savitzky-Golay filter** · `whitebox/savitzky_golay_2d_filter@1`: A smoothing that fits a surface of second order to each 5 x 5 window.
- **Sieve** · `whitebox/sieve@1`: Removes patches of a class smaller than a number of pixels.
- **Sky view factor** · `whitebox/sky_view_factor@1`: The share of the sky each pixel sees, from 0 (none) to 1 (open ground).
- **Standard deviation filter** · `whitebox/standard_deviation_filter@1`: The standard deviation of each pixel's window: how much the values vary around it.
- **Surface area ratio** · `whitebox/surface_area_ratio@1`: The area of the ground's surface over its area on the map (1 on flat ground).
- **Time in daylight** · `whitebox/time_in_daylight@1`: The share of the daylight hours each pixel is in the sun and not in the shade of the ground.

