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
| **Formulas** | |
| `formula_vegetation_indices` | EVI, NDRE and NDMI written as formulas from the Sentinel-2 bands. |
| **Python in the twin** (`code/python@1`, sandboxed) | |
| `python_vigor_gap` | A chlorophyll index and where each pixel lags its neighbourhood (scipy) (Monegros). |
| **Trees** | |
| `count_trees` | How many trees are in the plot, from the aerial photo? |
| `count_trees_http` | How many trees in any plot, asked over HTTP. |
| **Prescriptions and trials** | |
| `nitrogen_prescription_zones` | Three management zones by spring NDVI and a nitrogen rate for each (durum wheat, Córdoba). |
| **Fields and land** | |
| `field_segmentation` | Fields as polygons from a spring NDVI composite and its edges, no model (Écija). |
| **Water and weather** | |
| `aquacrop_model` | FAO's AquaCrop as one node: yield, irrigation every 10 days and where the water went, one output per variable (Córdoba). |
| `epanet_farm_main` | A farm's main line drawn on the map and solved with EPANET over the ground: the pressure at each hydrant and the water's speed in each pipe (Córdoba). |
| `epanet_inp_pumped` | A network pasted in as an EPANET .inp (a pond, a pump, a main and hydrants): each node's pressure and each link's flow. |
| **Terrain** | |
| `water_on_the_ground` | Where does water gather, stand and run on the field? (olive grove, Jaén) |
| **Disasters and drought** | |
| `burn_severity_dnbr` | How badly did the fire burn? dNBR in USGS classes (Sierra de la Culebra, 2022) |
| **Live: sensors and alerts** (`agrotwin run`) | |
| `frost_alarm_vineyard` | A message each morning after a night that froze the vine shoots. |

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
driving direction), then **Download**. The prescription example (`nitrogen_prescription_zones`) comes with that output already set: a Shapefile at the machine's
working width and driving direction, a KML for a spray drone, or an ISOXML task for an ISOBUS
terminal, written into `prescriptions/` when the twin runs.

The rest of the examples (more than sixty) are public flows in the flows hub, under the `agrotwin 1` account: open them from **Flows ▸ Explore**.

Run one in the editor with `just editor examples/<twin>.twin.yaml`. `functions/` holds example
Python functions (`agrotwin.functions`), not twins. `bindings/python/tests/test_examples.py`
checks that every twin here is one the engine takes.
