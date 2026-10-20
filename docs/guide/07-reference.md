# Command line and files

A cheat sheet for everything that is not the editor: the commands, the twin file, and where
agrotwin keeps things.

## The commands

Type `agrotwin` alone to open the editor. The rest:

- `agrotwin app [FOLDER]`: open the editor in your browser on a folder of twins (default
  `~/agrotwin`).
- `agrotwin ops [QUERY]`: every step by sector; with an id (`sentinel2/l2a@2`) one step in full
  (inputs, settings, outputs, examples); with words (`ndvi`) a search.
- `agrotwin check TWIN`: what each step gives (variable, units, grid) or the error and its fix.
  Nothing is downloaded.
- `agrotwin run TWIN`: run a twin as a service: endpoints, live inputs, triggers. `TWIN` may also be
  a run folder (`~/agrotwin/runs/north_block`).
- `agrotwin runs list|new|set|show|rm`: manage runs, one twin over many fields.
- `agrotwin serve [TWIN]`: the engine over local HTTP, for the editor.
- `agrotwin plugin list|enable|disable|install|add|pack`: plugins. See [Plugins](06-plugins.md).
- `agrotwin cloud enable|disable`: turn the flows hub on or off; with no argument, which it is.
- `agrotwin workspace`: prepare a folder where a coding assistant builds twins.
- `agrotwin draft`: the twin as the editor shows it now, saved or not (for the Console tab).

`agrotwin check`, `ops`, `serve` and `run` also take `--flows DIR` and `--functions DIR`: extra
folders of flows and of your own Python functions.

## The twin file

A twin is `<name>.twin.yaml`. The keys you will meet:

- `ir: agrotwin/1`: the format version. Always first.
- `nodes:`: the steps. Each has `id`, `op`, `inputs` (ids; `bands.nir` is one output of `bands`)
  and `params`.
- `crs:`: the CRS the twin computes in. Without it the engine uses the field's UTM zone.
- `scenarios:`: named scenarios: the layers each one replaces, by node id.
- `endpoints:`: the URLs a running twin answers.
- `triggers:`: what the running twin does by itself: files it writes, messages it sends.
- `flow:`: makes the twin a **flow**, a step other twins can use: its op id, title, summary, which
  inputs it takes and which settings it exposes.
- `modules:` and `requires:`: the plugins (by hash) and your functions (by hash) the twin runs.
  Written by the engine, never by you.

A node:

```yaml
- id: ndvi                          # letters, digits and _, not starting with a digit
  op: core/spectral_index@1         # namespace/name@version
  inputs: [bands.nir, bands.red]    # the ids it reads
  params: { index: ndvi }           # its settings
```

A setting may take its value from another step:

```yaml
- { id: threshold, op: core/number@1, params: { value: 0.6 } }
- { id: dense, op: core/expr@1, inputs: [ndvi, threshold], params: { expr: "ndvi > threshold" } }
```

Settings spelled any way the engine reads are rewritten to one form on save. The file you get
back is the same whoever wrote it.

### Times, durations and units

- Instants: `2026-05-15`, `2026-05-15T10:00:00+02:00` → `2026-05-15T08:00:00Z`.
- Relative: `now`, `now-P30D` (thirty days ago), `now-P1W`.
- Durations: `P1D` (day), `PT6H` (six hours), `P1W`, `P1M`, `P1Y`. `daily`, `24h` and `12min` are read
  and rewritten.
- Units: UCUM. `mm`, `Cel`, `kg/ha`, `%`, `m`, `1` for no units.
- CRS: `EPSG:32630`. `32630` and `epsg:32630` are read and rewritten.

## Where things are

- `~/agrotwin` (or the folder `AGROTWIN_HOME` names): everything of yours.
  - your twins (`*.twin.yaml`);
  - `flows/`: your own flows;
  - `functions/`: your Python functions;
  - `plugins/<name>/`: plugins you added or built;
  - `runs/<name>/`: runs (`run.yaml`, its `data/` and trigger state);
  - `docs/<namespace>/<name>.md`: step pages you wrote;
  - `plugins.yaml`, `cloud.yaml`, `models.yaml`: which plugins are on, the hub, your models.
- `~/.cache/agrotwin`: kept results. Safe to clear from the editor's cache button.
- `~/agrotwin/bin`: programs a plugin needed and the editor installed.

## Environment variables

Secrets are read from the environment where agrotwin runs and are never written in a twin.

- `AGROTWIN_HOME`: your folder instead of `~/agrotwin`.
- `AGROTWIN_PYTHON`: the Python the *Python* step runs (needs numpy).
- `AGROTWIN_GEOLIBRE`: the `geolibre` program the Whitebox plugin uses.
- `AGROTWIN_SMTP_HOST`, `_PORT`, `_USERNAME`, `_PASSWORD`, `_FROM`: email alerts.
- `AGROTWIN_TELEGRAM_TOKEN`: Telegram alerts.
- `AGROTWIN_HOOK_<NAME>`: a secret hook URL a trigger names as `to: ${AGROTWIN_HOOK_<NAME>}`.
- `AGROTWIN_MQTT_HOST`, `_USERNAME`, `_PASSWORD`: the broker for MQTT inputs and alerts.
- `AGROTWIN_DEVICES`: devices (`host:port`) a running twin may drive.
- `AGROTWIN_THREADS`: how many cores a run may use.
- `CDSE_CLIENT_ID`, `CDSE_CLIENT_SECRET`: your Copernicus Data Space account for its plugin.

## Output formats

A *Write file* output or a trigger can write: GeoJSON, a cloud-optimized GeoTIFF (`cog`), a
Shapefile (`shp`), KML, and ISOXML task data for ISOBUS terminals. A prescription takes the
machine's working width (`cell: 24m`), its driving direction (`heading`) and the units.

---

Next: **[Troubleshooting](08-troubleshooting.md)**.
