# examples

Example twins that come with agrotwin. The editor lists them under **Examples** in the twin
dropdown, apart from the user's own twins: one opens as a new twin of the user's folder, and Save
keeps the user's copy there (the examples themselves are never written). Each starts with a comment
whose first sentence is what the dropdown shows. The plots are real parcels from public
registers: the crops declared for the CAP in Spain (SIGPAC's declared-crop layer), France's
Registre Parcellaire Graphique, the Netherlands' Basisregistratie Gewaspercelen and the USDA's
Crop Sequence Boundaries, each picked so that the parcel grows the crop its twin is about. The
ones under **Around the world** and **Disasters and drought** are sets of parcels or areas around
real places, picked because a known event or landscape shows well there. Only the parcel's outline
and declared crop come from the register (public data, no holder); the rest is public satellite,
LiDAR and weather data.

| Twin | What it answers |
| --- | --- |
| **Satellite indices** | |
| `ndvi_mean_per_image` | The mean NDVI of a maize field for each image, from sowing to closed canopy (Monegros). |
| `ndvi_http` | The NDVI of any plot, asked from a browser. |
| `hail_damage_ndvi_drop` | Which part of the field did the hail hit? NDVI before and after the storm of 10 August 2026, damaged patches (Monegros). |
| `citrus_vigour_hls` | Vigour zones of an orange grove from Landsat and Sentinel-2 together (HLS, gaps filled) (Palma del Río). |
| `ndvi_history_modis` | Is this spring greener than last year's? MODIS NDVI per composite, 2024 against 2025 (Tomelloso). |
| `water_stress_ecostress` | Which part of the vineyard runs short of water in summer? ECOSTRESS stress index and actual ET, 70 m (Tomelloso; NASA Earthdata login). |
| `season_rain_chirps` | How much rain fell from January to June? CHIRPS against NASA POWER (Tomelloso). |
| `soil_moisture_gee` | How wet was the soil through the spring? ERA5-Land and SMAP from Google Earth Engine (Tomelloso; `gee` plugin and an Earth Engine account). |
| **Formulas** | |
| `formula_vegetation_indices` | EVI, NDRE and NDMI written as formulas from the Sentinel-2 bands. |
| `formula_radar_decibels` | Did the autumn rain wet the soil? Sentinel-1 in decibels, before and after (Tierra de Campos). |
| **Python in the twin** (`code/python@1`, sandboxed) | |
| `python_vigor_gap` | A chlorophyll index and where each pixel lags its neighbourhood (scipy) (Monegros). |
| `python_relative_vigor` | Each pixel's NDVI as a % of the plot's median (a shape's `mask`). |
| `python_crop_water_stress` | A crop water stress index from Landsat surface temperature (Albacete). |
| `python_canopy_gaps` | Where trees are missing in a grove, from LiDAR heights. |
| `python_pivot_rings` | Is the rim of a centre pivot drier? NDVI by distance to the edge (Albacete). |
| **Trees** | |
| `count_trees` | How many trees are in the plot, from the aerial photo? |
| `count_trees_three_ways` | The photo, LiDAR peaks and Python by crown area, side by side. |
| `count_trees_http` | How many trees in any plot, asked over HTTP. |
| `olive_canopy_cover_canopeo` | What % of an olive grove is canopy on a date? Canopeo on that year's aerial photo (Baena). |
| `almond_tree_gaps` | Where are trees missing in an almond orchard? LiDAR canopy gaps as regions. |
| **Prescriptions and trials** | |
| `nitrogen_prescription_zones` | Three management zones by spring NDVI and a nitrogen rate for each (durum wheat, Córdoba). |
| `maize_seeding_prescription` | Variable-rate maize seeding for the planter monitor, zones from the late-summer drydown (Illinois). |
| `nitrogen_strip_trial` | Nitrogen trial strips of 0, 60 and 120 kg N/ha (durum wheat, Carmona). |
| `fallow_weeds_spot_spray` | Weed patches in a fallow, for a selective spray (Albacete). |
| `yield_elevation_zones` | Zones from the crop's vigour (or the yield map) and the elevation together, a target for each (Tierra de Campos). |
| **Fertilising by the map** | |
| `nitrogen_topdress_wheat` | N topdressing on a line from weak to strong NDVI, in kg of urea (Tierra de Campos) |
| `phosphorus_by_removal` | P2O5 that the harvest of each yield zone takes away (Palouse, WA) |
| `slurry_stream_setback` | Hog manure by zones, none within 60 m of a stream (Iowa) |
| `lime_from_soil_samples` | Lime by the map from ten soil pH samples spread by inverse distance (Lugo) |
| **Spraying by the map** | |
| `vineyard_spray_volume` | Spray volume by canopy vigour, and tank loads (Rioja) |
| `olive_spray_volume_lidar` | Spray volume by tree row volume from LiDAR heights (Jaén) |
| `potato_haulm_killing` | Desiccant by how green the vines still are (Flevoland) |
| `cotton_growth_regulator` | Mepiquat where the cotton grows rank, none where it is weak (Lebrija, Seville) |
| `border_spray_canola` | Insecticide on the field's edge only, against flea beetles (Beauce) |
| `spot_spray_summer_fallow` | Herbicide on the summer weeds only, with a margin (Colorado) |
| `fungicide_rate_ndre_wheat` | Fungicide at flag leaf, full or reduced by the red-edge canopy (Beauce) |
| **Fields and land** | |
| `field_segmentation` | Fields as polygons from a spring NDVI composite and its edges, no model (Écija). |
| `sown_crops` | What was sown in each field this season (winter, summer or none)? Checked against the declared crops (Las Cabezas de San Juan). |
| `eudr_deforestation_check` | Was any forest cleared after 2020? (EUDR) (Paraguayan Chaco) |
| `parcel_vs_sown` | Does the sown field match the declared parcel? Shape steps, areas and NDVI (Simancas). |
| `maize_on_maize_rotation` | Which fields grew a summer crop two years running? (Landes) |
| `pasture_grazing_rotation` | Which paddock to graze next? Pasture cover from NDVI (Friesland). |
| `probe_placement_check` | Do the soil-moisture probes sit where the grove is typical? (Baena) |
| **Water and weather** | |
| `crop_water_use_kc` | Daily crop water use from a Kc made of NDVI times ET0 (Imperial Valley, CA). |
| `aquacrop_wheat_ndvi` | Durum wheat grown by FAO's AquaCrop from the weather, set against the canopy Sentinel-2 saw (Córdoba). |
| `aquacrop_model` | FAO's AquaCrop as one node: yield, irrigation every 10 days and where the water went, one output per variable (Córdoba). |
| `epanet_farm_main` | A farm's main line drawn on the map and solved with EPANET over the ground: the pressure at each hydrant and the water's speed in each pipe (Córdoba). |
| `epanet_inp_pumped` | A network pasted in as an EPANET .inp (a pond, a pump, a main and hydrants): each node's pressure and each link's flow. |
| `radar_wetting_events` | When did rain really wet the soil? Sentinel-1 changes of 3 dB against the rain. |
| `wheat_lodging_risk` | Where may the wheat lodge? A rank April canopy and the storm days of May and June (Normandy). |
| **Terrain** | |
| `steep_slopes` | Where are the slopes too steep to work across? (olive farm, Baena) |
| `water_on_the_ground` | Where does water gather, stand and run on the field? (olive grove, Jaén) |
| `water_paths_3d` | Where does the rain go on a hillside farm? Streams, height above them, wetness and landforms, to see in 3D (vineyard valley, Priorat) |
| `erosion_cover_crops` | Where does an olive grove on a slope need cover crops first? (Jaén) |
| `waterlogging_near_drains` | Which parts of the field flood or stay wet first? (wheat, Carmona) |
| `landform_zones` | Which parts of the field are ridges, slopes or hollows? (wheat, Carmona) |
| `frost_pockets` | Which vineyards sit in a frost pocket? (Ribera del Duero) |
| `vineyard_site_terraces` | Steep south-facing slopes for new vines (Douro Valley). |
| `grassed_waterways` | Where should grassed waterways go? Channels and stream power over 330 ha of cereal fields (campiña of Córdoba) |
| **Around the world** | |
| `center_pivots` | How many centre pivots are watering, and how many hectares? (Kansas) |
| `greenhouses_almeria` | How much of the land is under plastic? (Campo de Dalías, Almería) |
| `irrigated_land_summer` | Which land is irrigated, green in the dry summer? (La Mancha) |
| `olive_cover_crop_check` | Do the olive groves keep a green cover in winter? CAP eco-scheme (Úbeda, Jaén) |
| `canola_bloom` | Which fields are rapeseed in bloom? Yellowness index, checked against the declared fields (Indre, France) |
| `crop_residue_tillage` | Tilled or left under residue after harvest? NDTI (Iowa) |
| `vineyard_harvest_zones` | Three vigour zones for a selective grape harvest (Ribera del Duero) |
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
| `ndvi_drop_alert` | A message when part of a peach orchard turns less green in a new image (Lleida). |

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
driving direction), then **Download**. The prescription examples (`nitrogen_prescription_zones`,
`nitrogen_topdress_wheat`, `phosphorus_by_removal`, `lime_from_soil_samples`,
`maize_seeding_prescription`, `cotton_growth_regulator`, `spot_spray_summer_fallow`,
`fungicide_rate_ndre_wheat`) come with that output already set: a Shapefile at the machine's
working width and driving direction, a KML for a spray drone, or an ISOXML task for an ISOBUS
terminal, written into `prescriptions/` when the twin runs.

Run one in the editor with `just editor examples/<twin>.twin.yaml`. `functions/` holds example
Python functions (`agrotwin.functions`), not twins. `bindings/python/tests/test_examples.py`
checks that every twin here is one the engine takes.
