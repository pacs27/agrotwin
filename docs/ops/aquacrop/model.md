# AquaCrop

`aquacrop/model` · AquaCrop · FAO's AquaCrop crop model

The crop's canopy, biomass and yield, and where its water went, day by day, grown by FAO's
AquaCrop from the weather, the crop, the soil and how the field is managed.

## What it does

AquaCrop (Steduto, Hsiao, Raes and Fereres; FAO) grows a crop from the water it gets. The green
canopy expands and declines by the crop's own curves (`CGC`, `CCx`, `CDC`); transpiration is that
canopy times ET0 and `Kcb`, slowed when the root zone dries past the stress thresholds (`p_up`,
`p_lo`); biomass is the water transpired times the water productivity `WP`, normalised for ET0
and raised by CO2; the yield is biomass times a harvest index (`HI0`) that stress adjusts. The
soil is a column of compartments with its own water balance: infiltration, runoff (curve number),
drainage, evaporation and capillary rise from a water table.

The model runs with AquaCrop-OSPy (Foster et al. 2017, Kelly and Foster 2021), validated against
FAO's AquaCrop. Each pixel of the weather's grid is one simulation (pixels with the same inputs
are simulated once). The node has one output per variable, read as `<node>.<output>`; the outputs
of one node are one simulation, and a run computes only those something reads.

## When to use it

- How much a crop yields with the weather, soil and water it had, or would have: rainfed against
  irrigated, sowing dates, a drier or a CO2-richer future.
- How much and when to irrigate: the `irrigation` output of an irrigated season.
- Where the water goes: transpired, evaporated, run off or drained below the roots.
- To calibrate the canopy to what a satellite saw, see Calibrate canopy (`aquacrop/fit_canopy`).

## Inputs

- **tmin**, **tmax**: the lowest and highest air temperature of each day (°C).
- **rain**: the rain of each day (mm).
- **et0**: the reference evapotranspiration of each day (mm/d), FAO-56.
- **soil** (optional): the soil's texture class pixel by pixel (Texture class), so each part of
  the field grows on its own soil; the `soil` setting is then left out.

The four weather layers are daily, with no gaps, on one grid: Open-Meteo's `tmin`, `tmax`, `rain`
and `et0` (one node, four outputs) are.

## Settings

Every setting can be written in the box or wired from a setting node. The ones that take a
record or a table (`crop`, `soil`, `field`, `schedule`, `water_table`) are best wired from a
**Data** setting (`core/data`), written as YAML, JSON or CSV.

- **crop** (default `wheat`): one of AquaCrop's crops as it is, or a record that starts from one
  (`preset`) and changes any of its parameters by name. `preset: custom` starts from none and
  gives them all. The crops: `wheat` (wheat, calendar days), `wheat_gdd` (wheat, growing degree days), `barley` (barley, calendar days), `barley_gdd` (barley, growing degree days), `maize` (maize, calendar days), `maize_gdd` (maize, growing degree days), `sorghum` (sorghum, calendar days), `sorghum_gdd` (sorghum, growing degree days), `paddy_rice` (transplanted paddy rice, calendar days), `paddy_rice_gdd` (transplanted paddy rice, growing degree days), `cotton` (cotton, calendar days), `cotton_gdd` (cotton, growing degree days), `sunflower` (sunflower, calendar days), `sunflower_gdd` (sunflower, growing degree days), `soybean` (soybean, calendar days), `soybean_gdd` (soybean, growing degree days), `dry_bean` (dry bean, calendar days), `dry_bean_gdd` (dry bean, growing degree days), `potato` (potato, calendar days), `potato_gdd` (potato, growing degree days), `sugar_beet` (sugar beet, calendar days), `sugar_beet_gdd` (sugar beet, growing degree days), `tomato` (processing tomato, calendar days), `tomato_gdd` (processing tomato, growing degree days), `quinoa` (quinoa, calendar days), `tef` (tef, calendar days), `cassava` (cassava, calendar days), `sugar_cane` (sugar cane, calendar days), `alfalfa_gdd` (alfalfa, growing degree days).
- **soil** (default `loam`): one of AquaCrop's soils as it is (`sand`, `loamy_sand`, `sandy_loam`, `loam`, `silt_loam`, `silt`, `sandy_clay_loam`, `clay_loam`, `silt_clay_loam`, `sandy_clay`, `silt_clay`, `clay`, `paddy`),
  or a record: `preset` and any of the soil's own parameters, or its own `layers`.
- **sowing** (default: the weather's first day): the sowing day. The weather before it is not
  read; those days are a bare field in the outputs.
- **harvest**: the latest harvest day, when the crop has not matured before.
- **initial_water** (default `100`): the soil's water at sowing, in % of its available water;
  `fc` (100), `wp` (0) or `sat` (saturated).
- **irrigation** (default `rainfed`): `rainfed`; `refill`, back to field capacity when the root
  zone falls below `threshold`; `top_up`, each day to keep `threshold`; `interval`, back to field
  capacity every `interval` days; `schedule`, the dates and depths of `schedule`.
- **threshold** (default `50`): with `refill` or `top_up`, % of the root zone's available water;
  four of them (`[60, 50, 40, 30]`) for one per stage: emergence, canopy growth, full canopy,
  senescence.
- **interval** (default `3`): with `interval`, days between irrigations.
- **schedule**: with `schedule`, a table of `date` and `depth` (mm).
- **max_irrigation** (default `25`): the most one day's irrigation gives (mm); a scheduled
  depth above it is cut to it.
- **efficiency** (default `100`): % of the water applied that reaches the soil.
- **wetted** (default `100`): % of the ground the irrigation wets (less for drip).
- **season_max**: the most the season's irrigation gives (mm).
- **field**: the field's management, a record (below).
- **water_table**: the depth of a water table (m), constant, or a table of `date` and `depth`
  (m) as it moves.
- **co2** (default: each year's measured): the air's CO2 in ppm, or a scenario whose yearly CO2
  AquaCrop reads: `ssp119`, `ssp126`, `ssp245`, `ssp370`, `ssp434`, `ssp460`, `ssp534os`,
  `ssp585`.

### The crop record

A record names the crop it starts from and the parameters it changes, by AquaCrop's names (any
case: `ccx` is `CCx`):

```yaml
preset: maize_gdd
CCx: 0.9
Maturity: 1700
HI0: 0.5
```

Times are growing degree days (°C·d) for a crop counted in them (`CalendarType: 2`, the `_gdd`
crops) and days otherwise. Every parameter:

**Kind and calendar**

- `CropType`: the crop's kind: 1 leafy vegetable, 2 root or tuber, 3 fruit or grain
- `PlantMethod`: 0 transplanted, 1 sown
- `CalendarType`: how its stages are counted: 1 calendar days, 2 growing degree days
- `SwitchGDD`: 1 converts stages given in calendar days to degree days for the weather
- `SwitchGDDType`: how calendar days become degree days: `mean` or `median` of the years
- `GDDmethod`: how degree days are counted: 1, 2 or 3 (AquaCrop's methods)

**Stages (°C·d or days, by `CalendarType`)**

- `Emergence`: sowing to emergence (°C·d or days)
- `MaxRooting`: sowing to the deepest roots (°C·d or days)
- `Senescence`: sowing to the start of senescence (°C·d or days)
- `Maturity`: sowing to maturity (°C·d or days)
- `HIstart`: sowing to the start of yield formation (°C·d or days)
- `Flowering`: how long flowering lasts (°C·d or days)
- `YldForm`: how long yield formation lasts (°C·d or days)

**Stages in calendar days**

- `EmergenceCD`: sowing to emergence (days)
- `MaxRootingCD`: sowing to the deepest roots (days)
- `SenescenceCD`: sowing to the start of senescence (days)
- `MaturityCD`: sowing to maturity (days)
- `HIstartCD`: sowing to the start of yield formation (days)
- `FloweringCD`: how long flowering lasts (days)
- `YldFormCD`: how long yield formation lasts (days)

**Temperature**

- `Tbase`: base temperature, below which the crop does not develop (°C)
- `Tupp`: upper temperature, above which development does not speed up (°C)
- `PolHeatStress`: 1 when heat at flowering hurts pollination
- `Tmax_up`: highest temperature at which pollination starts to fail (°C)
- `Tmax_lo`: highest temperature at which pollination fails entirely (°C)
- `PolColdStress`: 1 when cold at flowering hurts pollination
- `Tmin_up`: lowest temperature at which pollination starts to fail (°C)
- `Tmin_lo`: lowest temperature at which pollination fails entirely (°C)
- `TrColdStress`: 1 when cold slows transpiration
- `GDD_up`: degree days a day below which cold stress on transpiration starts (°C·d)
- `GDD_lo`: degree days a day at which transpiration stops for cold (°C·d)

**Roots**

- `Zmin`: the roots' depth at sowing (m)
- `Zmax`: the roots' greatest depth (m)
- `fshape_r`: shape of the roots' deepening
- `SxTopQ`: water the roots take at the top of the root zone (m³/m³/d)
- `SxBotQ`: water the roots take at the bottom of the root zone (m³/m³/d)
- `PctZmin`: share of Zmin the roots reach at sowing (%)
- `fshape_ex`: shape of the water stress on root deepening

**Canopy**

- `SeedSize`: the ground a seedling covers at emergence (cm²)
- `PlantPop`: plants per hectare
- `CCx`: the greatest canopy cover (fraction, 0 to 1)
- `CGC`: canopy growth coefficient (fraction per °C·d or per day)
- `CDC`: canopy decline coefficient (fraction per °C·d or per day)
- `CGC_CD`: canopy growth coefficient per calendar day
- `CDC_CD`: canopy decline coefficient per calendar day
- `CCmin`: the smallest canopy that still forms yield (fraction)

**Transpiration and biomass**

- `Kcb`: crop transpiration coefficient at full canopy
- `fage`: how Kcb declines as the canopy ages (% a day)
- `WP`: water productivity normalised for ET0 and CO2 (g/m²)
- `WPy`: water productivity during yield formation (% of WP)
- `fsink`: how much the crop gains from more CO2 (0 to 1)
- `bsted`: CO2 effect on WP (Steduto et al. 2007)
- `bface`: CO2 effect on WP (FACE experiments)
- `fshape_b`: shape of the biomass cut for too few degree days
- `a_Tr`: how transpiration falls once senescence starts
- `ET0dorm`: ET0 of a dormant period during early senescence (mm)

**Yield**

- `HI0`: reference harvest index (fraction)
- `HIini`: harvest index at the start of yield formation (fraction)
- `dHI_pre`: most the harvest index rises for water stress before flowering (%)
- `a_HI`: how the harvest index rises when growth is cut during yield formation
- `b_HI`: how the harvest index falls when stomata close during yield formation
- `dHI0`: most the harvest index may rise above HI0 (%)
- `Determinant`: 1 for a determinate crop
- `exc`: the most the canopy grows past what yield needs (%)
- `YldWC`: the water in the harvested part (%), for the fresh yield
- `MaxFlowPct`: point of flowering at which flowering peaks (%)

**Water stress (fractions of the root zone's available water)**

- `p_up1`: root zone depletion at which canopy expansion starts to slow (fraction)
- `p_up2`: depletion at which stomata start to close (fraction)
- `p_up3`: depletion at which the canopy starts to senesce early (fraction)
- `p_up4`: depletion at which pollination starts to fail (fraction)
- `p_lo1`: depletion at which canopy expansion stops (fraction)
- `p_lo2`: depletion at which stomata close entirely (fraction)
- `p_lo3`: depletion of full early senescence (fraction)
- `p_lo4`: depletion at which pollination fails entirely (fraction)
- `fshape_w1`: shape of the water stress on canopy expansion
- `fshape_w2`: shape of the water stress on stomata
- `fshape_w3`: shape of the water stress on senescence
- `fshape_w4`: shape of the water stress on pollination
- `ETadj`: 1 adjusts the stress thresholds to the day's ET0
- `beta`: how much early senescence lowers p_lo3 (%)

**Waterlogging and germination**

- `Aer`: water below saturation at which waterlogging starts to stress the crop (% vol)
- `LagAer`: days of waterlogging before it stresses the crop
- `GermThr`: share of the top soil's water needed to germinate (fraction)

**Sowing when the weather allows (`PlantTrigger: 1`)**

- `PlantTrigger`: 1 waits to sow until the conditions below are met
- `PlantTempThr`: mean temperature needed to sow (°C)
- `PlantTWindow`: days in a row that temperature is needed
- `PlantRainThr`: rain needed to sow (mm, over `PlantRainWindow`)
- `PlantRainWindow`: days the rain is added up over
- `PlantSMThr`: top soil water needed to sow (m³/m³)
- `PlantMaxDelay`: the most days sowing may wait

### The soil record

One of AquaCrop's soils with some of its parameters changed:

```yaml
preset: clay_loam
cn: 80
z_res: 0.8
```

Or a soil of your own, its layers top to bottom, each from its texture (Saxton and Rawls 2006)
or from its water retention:

```yaml
layers:
  - {thickness: 0.3, sand: 35, clay: 25, organic_matter: 2}
  - {thickness: 1.5, wp: 0.18, fc: 0.33, sat: 0.47, ksat: 150}
z_res: 1.2
```

A layer:

- `thickness`: how thick the layer is (m)
- `sand`: sand (%)
- `clay`: clay (%)
- `organic_matter`: organic matter (%)
- `wp`: water at the wilting point (m³/m³)
- `fc`: water at field capacity (m³/m³)
- `sat`: water at saturation (m³/m³)
- `ksat`: saturated hydraulic conductivity (mm/d)
- `penetrability`: how easily roots go through it (%); 100 when not given

The soil's own parameters:

- `cn`: curve number, how much rain runs off
- `calc_cn`: 1 works the curve number out from the top layer's Ksat
- `rew`: readily evaporable water (mm)
- `adj_rew`: 1 uses `rew` as given, 0 works it out from the top layer
- `z_res`: depth of a layer roots cannot pass (m); none when not given
- `evap_z_surf`: thickness of the soil's evaporating surface (m)
- `evap_z_min`: least depth evaporation draws from (m)
- `evap_z_max`: most depth evaporation draws from (m)
- `kex`: greatest soil evaporation coefficient
- `f_evap`: shape of the fall of evaporation as the surface dries
- `f_wrel_exp`: relative water at which the evaporating layer deepens
- `fwcc`: how much a withered canopy shelters the soil from evaporation
- `z_cn`: top soil the curve number reads its water from (m)
- `z_germ`: top soil germination reads its water from (m)
- `adj_cn`: 1 adjusts the curve number to the top soil's water
- `fshape_cr`: shape of the capillary rise from a water table
- `z_top`: top soil whose water sets the stress at emergence (m)
- `tile_drainage`: 1 when the field has tile drains
- `drain_depth`: depth of the tile drains (m)
- `drain_target`: water the drains bring the soil down to (m³/m³); field capacity when not given
- `drain_coeff`: share of the excess water the drains take each day (0 to 1)
- `compartments`: thickness of each of the soil's compartments, top to bottom (m); 12 of 0.1 m when not given

### The field record

```yaml
mulch: 30
bunds: 0.2
```

- `mulch`: the ground covered by mulch, crop residue or plastic (%)
- `mulch_factor`: how much the mulch cuts evaporation (0 to 1); 0.5 when not given
- `bunds`: height of the bunds that hold water on the field (m)
- `bund_water`: water held by the bunds at the start (mm)
- `curve_number_adj`: change in the soil's curve number from the field's tillage (%)
- `no_runoff`: 1 when the field lets no water run off

### Tables of dates

`schedule` and a moving `water_table` are tables of `date` and `depth`, as YAML or as CSV with a
header row (a Data setting reads both):

```
date,depth
2026-05-01,30
2026-05-15,25
```

## Output

One output per variable, each a map for every day of the weather (read as `<node>.<output>`):

- `canopy_cover` (%): the share of the ground the green canopy covers, what NDVI sees.
- `biomass` (t/ha): the dry above-ground biomass grown so far.
- `yield` (t/ha): the dry yield so far; its last day is the season's yield.
- `fresh_yield` (t/ha): the yield with the water its harvested part holds (`YldWC`).
- `potential_yield` (t/ha): the dry yield with no water stress; its gap to `yield` is what water
  cost.
- `harvest_index` (%): the share of the biomass that is yield.
- `root_depth` (m): the depth the roots reach.
- `growing_degree_days` (K·d, the same number as °C·d): the degree days since sowing.
- `transpiration`, `evaporation`, `irrigation`, `runoff`, `drainage` (mm): the water of each day.
- `root_zone_water` (mm): the water held in the root zone.

After harvest the field is bare: the yields are kept, the day's water is 0 and the root zone's
water is no longer followed.

## Example

A maize of its own on a soil of its own, irrigated by a schedule; the records are Data settings
wired into the crop model:

```yaml
- {id: weather, op: openmeteo/daily@1, inputs: [field], params: {start: "2026-04-01", end: "2026-09-30"}}
- id: my_maize
  op: core/data@1
  params:
    value: {preset: maize_gdd, CCx: 0.92, Maturity: 1700}
- id: my_soil
  op: core/data@1
  params:
    value:
      layers:
        - {thickness: 0.3, sand: 35, clay: 25, organic_matter: 2}
        - {thickness: 1.5, wp: 0.18, fc: 0.33, sat: 0.47, ksat: 150}
- id: my_schedule
  op: core/data@1
  params:
    value: "date,depth\n2026-06-01,30\n2026-06-15,30\n2026-07-01,35"
- id: crop
  op: aquacrop/model@1
  inputs: [weather.tmin, weather.tmax, weather.rain, weather.et0]
  params:
    crop: {from: my_maize}
    soil: {from: my_soil}
    sowing: "2026-04-15"
    irrigation: schedule
    schedule: {from: my_schedule}
    max_irrigation: 40
- {id: season_irrigation, op: core/running_total@1, inputs: [crop.irrigation]}
```

`examples/aquacrop_model.twin.yaml` and `examples/aquacrop_inputs.twin.yaml` are whole twins.

## Limits

- One crop per season, sown once; no rotation or ratoon.
- The soil's salinity and fertility are not modelled: a crop short of nitrogen grows as AquaCrop's
  own; lower `CCx` and `WP` to stand for it.
- The weather is daily and the same within a pixel of its grid; Open-Meteo's is about 10 km.
- Needs `aquacrop` where the twin runs (`uv pip install aquacrop`).

## References

- [AquaCrop, FAO](https://www.fao.org/aquacrop)
- [Steduto, Hsiao, Raes and Fereres 2009, AquaCrop: the FAO crop model to simulate yield response to water](https://doi.org/10.2134/agronj2008.0139s)
- [Foster et al. 2017, AquaCrop-OS](https://doi.org/10.1016/j.agwat.2016.11.015)
- [Kelly and Foster 2021, AquaCrop-OSPy](https://doi.org/10.1016/j.agwat.2021.107062)
- [Saxton and Rawls 2006, soil water characteristics from texture and organic matter](https://doi.org/10.2136/sssaj2005.0117)
