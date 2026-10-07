# examples

Example twins that come with agrotwin. The editor lists them under **Examples** in the twin
dropdown, apart from the user's own twins: one opens as a new twin of the user's folder, and Save
keeps the user's copy there (the examples themselves are never written). Each starts with a comment
whose first sentence is what the dropdown shows. The plots are made up; the ones under **Around
the world** and **Disasters and drought** are areas around real places, picked because a known
event or landscape shows well there (public satellite and weather data, no farm's own data).

| Twin | What it answers |
| --- | --- |
| **Satellite indices** | |
| `ndvi_above_04` | Where is the crop green and dense? |
| `ndvi_mean_per_image` | The mean NDVI of the plot for each image of the month. |
| `ndvi_by_hand` | NDVI and SAVI built by hand from the red and near-infrared bands of Sentinel-2. |
| `ndvi_http` | The NDVI of any plot, asked from a browser. |
| `hail_damage_ndvi_drop` | Which part of the field did the hail hit? NDVI before and after the storm, damaged patches. |
| `citrus_vigour_hls` | Vigour zones of a citrus grove from Landsat and Sentinel-2 together (HLS, gaps filled). |
| **Formulas** | |
| `formula_vegetation_indices` | EVI, NDRE and NDMI written as formulas from the Sentinel-2 bands. |
| `formula_frost_days` | How many frost days per month, with thresholds in °C checked by units. |
| `formula_radar_decibels` | Is the soil wetter than two weeks ago? Sentinel-1 in decibels. |
| **Python in the twin** (`code/python@1`, sandboxed) | |
| `python_vigor_gap` | A chlorophyll index and where each pixel lags its neighbourhood (scipy). |
| `python_relative_vigor` | Each pixel's NDVI as a % of the plot's median (a shape's `mask`). |
| `python_growing_degree_days` | Growing degree days (base 10, cap 30 °C), per week and month. |
| `python_crop_water_stress` | A crop water stress index from Landsat surface temperature. |
| `python_canopy_gaps` | Where trees are missing in a grove, from LiDAR heights. |
| `python_chill_hours` | Winter chill hours of a pistachio orchard from daily min and max (Kern County, CA). |
| `python_pivot_rings` | Is the rim of a centre pivot drier? NDVI by distance to the edge (Kansas). |
| `python_field_uniformity` | How even is the crop, image by image? NDVI coefficient of variation (Kansas). |
| **Trees** | |
| `count_trees` | How many trees are in the plot, from the aerial photo? |
| `count_trees_lidar` | How many trees are in the plot, from LiDAR heights? |
| `count_trees_three_ways` | The photo, LiDAR peaks and Python by crown area, side by side. |
| `count_trees_http` | How many trees in any plot, asked over HTTP. |
| `drone_plant_count` | Plants in a drone orthomosaic (excess green and peaks). |
| `almond_tree_gaps` | Where are trees missing in an almond orchard? LiDAR canopy gaps as regions. |
| **Prescriptions and trials** | |
| `nitrogen_prescription_zones` | Three management zones by NDVI and a nitrogen rate for each. |
| `maize_seeding_prescription` | Variable-rate maize seeding for the planter monitor. |
| `nitrogen_strip_trial` | Nitrogen trial strips of 0, 60 and 120 kg N/ha. |
| `fallow_weeds_spot_spray` | Weed patches in a fallow, for a selective spray. |
| `yield_elevation_zones` | Zones from the yield map and the elevation together, a target yield for each. |
| **Fertilising by the map** | |
| `nitrogen_topdress_wheat` | N topdressing on a line from weak to strong NDVI, in kg of urea (Tierra de Campos) |
| `phosphorus_by_removal` | P2O5 that the harvest of each yield zone takes away (Palouse, WA) |
| `slurry_stream_setback` | Hog manure by zones, none within 60 m of a ditch (Iowa) |
| `lime_from_soil_samples` | Lime by the map from twelve soil pH samples spread by inverse distance (Lugo) |
| **Spraying by the map** | |
| `vineyard_spray_volume` | Spray volume by canopy vigour, and tank loads (Marlborough, NZ) |
| `olive_spray_volume_lidar` | Spray volume by tree row volume from LiDAR heights (Jaén) |
| `potato_haulm_killing` | Desiccant by how green the vines still are (Red River Valley, ND) |
| `cotton_growth_regulator` | Mepiquat where the cotton grows rank, none where it is weak (Lebrija, Seville) |
| `border_spray_canola` | Insecticide on the field's edge only, against flea beetles (Saskatchewan) |
| `spot_spray_summer_fallow` | Herbicide on the summer weeds only, with a margin (Western Australia) |
| `fungicide_rate_ndre_wheat` | Fungicide at flag leaf, full or reduced by the red-edge canopy (Beauce) |
| **Fields and land** | |
| `field_segmentation` | Fields as polygons from a spring NDVI composite, no model. |
| `sown_crops` | What was sown in each zone this season (winter, summer or none). |
| `eudr_deforestation_check` | Was any forest cleared after 2020? (EUDR) |
| `parcel_vs_sown` | Does the sown field match the declared parcel? Shape steps, areas and NDVI. |
| `maize_on_maize_rotation` | Which fields grew a summer crop two years running? (Po valley) |
| `pasture_grazing_rotation` | Which paddock to graze next? Pasture cover from NDVI (Waikato, NZ). |
| `probe_placement_check` | Do the soil-moisture probes sit where the grove is typical? |
| **Water and weather** | |
| `olive_water_need` | ET0 times Kc minus rain, per week. |
| `crop_water_use_kc` | Daily crop water use from a Kc made of NDVI times ET0 (Imperial Valley, CA). |
| `spray_window` | Days calm and dry enough to spray, per week (Champagne). |
| `downy_mildew_risk` | Primary infection days of vine downy mildew by the 3-10 rule (Bordeaux, 2024). |
| `wheat_heat_stress` | Days above 35 °C during grain filling, 2021 against the 2022 heatwave (Punjab). |
| `wheat_yield_potential` | Water-limited wheat yield from growing-season rain (Western Australia). |
| `et0_station_corrected` | ET0 corrected against a station, crop water deficit per month. |
| `olive_irrigation_by_month` | Irrigation by the soil water balance, Kc and a deficit strategy by month, each step a node. |
| `radar_wetting_events` | When did rain really wet the soil? Sentinel-1 changes of 3 dB against the rain. |
| `potato_late_blight_hutton` | Hutton periods for potato late blight, two warm humid days in a row (Flevoland). |
| `maize_sowing_window` | When is it warm enough to sow maize? Five warm days in a row and a dry one (Navarre). |
| `wheat_lodging_risk` | Where may the wheat lodge? A rank April canopy and the storm days of May and June (Normandy). |
| **Terrain** | |
| `steep_slopes` | Where are the slopes too steep to work across? |
| `water_on_the_ground` | Where does water gather, stand and run on the field? |
| `erosion_cover_crops` | Where does an olive grove on a slope need cover crops first? |
| `waterlogging_near_drains` | Which parts of the field flood or stay wet first? |
| `landform_zones` | Which parts of the field are ridges, slopes or hollows? |
| `frost_pockets` | Where does cold air pool on frosty nights? (Ribera del Duero) |
| `vineyard_site_terraces` | Steep south-facing slopes for new vines (Douro Valley). |
| `grassed_waterways` | Where should grassed waterways go? Channels, stream power and plan curvature. |
| `land_levelling_cut_fill` | How much earth to level a furrow-irrigated field? Cut and fill in m³ from LiDAR. |
| **Around the world** | |
| `center_pivots` | How many centre pivots are watering, and how many hectares? (Kansas) |
| `greenhouses_almeria` | How much of the land is under plastic? (Campo de Dalías, Almería) |
| `irrigated_land_summer` | Which land is irrigated, green in the dry summer? (La Mancha) |
| `olive_cover_crop_check` | Does the olive grove keep a green cover in winter? CAP eco-scheme (Jaén) |
| `canola_bloom` | Which fields are canola in bloom? Yellowness index (Saskatchewan) |
| `crop_residue_tillage` | Tilled or left under residue after harvest? NDTI (Iowa) |
| `vineyard_harvest_zones` | Three vigour zones for a selective grape harvest (Napa Valley) |
| `rice_flooding_ebro` | When are the rice paddies flooded? Share under water per image (Ebro Delta) |
| `rice_radar_mekong` | Two rice crops followed by radar through the monsoon (Mekong Delta) |
| **Disasters and drought** | |
| `burn_severity_dnbr` | How badly did the fire burn? dNBR in USGS classes (Sierra de la Culebra, 2022) |
| `flood_extent_radar` | Which fields were under water? Sentinel-1 before and after (Emilia-Romagna, 2023) |
| `drought_ndvi_anomaly` | What the 2023 drought cost the rain-fed cereals (Segarra, Lleida) |
| `reservoir_drought` | How far the Sau reservoir shrank in the 2024 drought (Barcelona) |
| **Live: sensors and alerts** (`agrotwin run`) | |
| `frost_alarm_vineyard` | A message each morning after a night that froze the vine shoots. |
| `soil_probe_irrigation_alarm` | A message when the soil probes (MQTT) stay too dry for three hours. |
| `rain_gauge_water_balance` | The soil water from the farm's own rain gauge (posted over HTTP), asked over HTTP. |
| `ndvi_drop_alert` | A message when part of an orchard turns less green in a new image. |

The prescriptions are built from plain steps. The numbers to set (rates, thresholds, the
fertiliser's content, the tank) are **Number** nodes at the top. A rate in each zone is a
Formula such as `(zones == 1) * low + (zones == 2) * mid + (zones == 3) * high`. A total to buy
or load is the rate times a pixel's area, added up over the field. Scenarios try other sets of
numbers (pick one at the top of the editor). The quickest way to a prescription is **Add a next step →
Reclassify** on any computed map: it adds a Reclassify step that cuts the map into classes (of the
same area, of equal steps, or one per zone), and its panel gives each class its rate and shows
the hectares of each and the product the field takes. To take a prescription to the machine, add a
**Write file** output after it (**Add a next step → Outputs**, or from the palette), choose
Shapefile or KML and the working width (cells as wide as the boom or spreader, turned to the
driving direction), then **Download**.

Run one in the editor with `just editor examples/<twin>.twin.yaml`. `functions/` holds example
Python functions (`agrotwin.functions`), not twins. `bindings/python/tests/test_examples.py`
checks that every twin here is one the engine takes.
