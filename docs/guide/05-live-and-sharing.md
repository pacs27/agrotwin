# Live twins, runs and sharing

A twin in the editor answers a question once. The same file can also answer it every morning,
answer it for any field a browser sends, listen to sensors, send you an alert, and be shared with
other people. This page covers that.

![A twin file goes into agrotwin run and comes out as three doors: URLs that answer, sensor readings that arrive, a clock that fires alerts](../images/tutorial-live-service.svg)

## Run a twin as a service

```sh
agrotwin run field.twin.yaml
```

The twin now runs by itself. It does three things, and a twin may do any of them:

- **Answers URLs** (its `endpoints:`).
- **Takes readings** from webhooks and MQTT sensors (its live inputs).
- **Ticks its schedule** and sends alerts (its `triggers:`).

It listens on `127.0.0.1` only, so nothing outside your computer can reach it, unless you start
it with `--token <secret>`. (From the editor, the button in the top bar that shows `:8766` does
the same for the twins you have open.)


**Try it now.** Open the example `ndvi_http` (`http://127.0.0.1:8765/?twin=ndvi_http`) and press
**Run** at the top right. Then click any **HTTP in** step: the panel on the right shows its address
and a ready-made `curl` line.

![The ndvi_http example: four HTTP in steps on the left, the plot, the Sentinel-2 images and the NDVI in the middle, four answer steps on the right; the HTTP in panel shows its address and a curl line](../images/tutorial-live-httpin.webp)

### Endpoints: a URL that answers


![A browser or curl sends a plot to the twin and gets back a map page, a PNG, JSON numbers or a GeoTIFF](../images/tutorial-live-endpoint.svg)

An endpoint turns a layer into a URL. This is the whole file of an NDVI map for any plot
(`examples/ndvi_http.twin.yaml`):

```yaml
endpoints:
  - { path: ndvi/map,   layer: ndvi, format: map,  options: { palette: vegetation, min: 0, max: 1 }, shape: plot }
  - { path: ndvi,       layer: ndvi, format: png,  options: { palette: vegetation, min: 0, max: 1 }, shape: plot }
  - { path: ndvi/stats, layer: ndvi, format: json, shape: plot }
  - { path: ndvi.tif,   layer: ndvi, format: cog,  shape: plot }
```

- `layer` is the node whose result is served.
- `format` is `map` (a page with a map you can point at), `png`, `json` (statistics) or `cog` (a
  GeoTIFF for any GIS).
- `shape: plot` says that the request brings its own plot in place of the node `plot`: by
  `?bbox=west,south,east,north`, or by posting a GeoJSON. Without it the twin's own plot answers.

```sh
curl "http://127.0.0.1:8766/ndvi/stats?bbox=-5.2888,37.7037,-5.2860,37.7070"
curl -X POST http://127.0.0.1:8766/ndvi -d @my_plot.geojson -o ndvi.png
```

The first answer for a plot downloads its images; asking again reads the cache.

In the editor an endpoint is two steps: an **HTTP in** (the address) and an **Image out**, **JSON out**,
**HTML out** or similar (what it answers with). Click the answer step: it shows the layer it serves,
its colours and a link to try.

![The Image out step selected: it answers with the ndvi layer as a PNG, with the vegetation colours from 0 to 1, and shows the address to try](../images/tutorial-live-imageout.webp)

### Readings: sensors in


![A gateway posting to a path and an MQTT broker feed the twin's input steps; readings land in data/ as a points layer](../images/tutorial-live-sensors.svg)

Add an **HTTP in** (`http/webhook@1`) step and your sensors or gateway `POST` to `/<path>` of the
running twin. Add an **MQTT subscribe** (`mqtt/subscribe@1`) step to read topics from a broker;
give the credentials in `AGROTWIN_MQTT_USERNAME` and `AGROTWIN_MQTT_PASSWORD`, and the broker in
`AGROTWIN_MQTT_HOST`. Readings are kept in the twin's `data/` folder and arrive as a points
layer, one point per sensor and a step per time.



### Triggers: do something on a schedule or a change


![A schedule and a frost_night layer feed a Notify step that can send email, Telegram, MQTT or HTTP, or write a file](../images/tutorial-live-trigger.svg)

A trigger watches a layer and acts. This one writes to a grower each morning when the last night
froze (`examples/frost_alarm_vineyard.twin.yaml`):

```yaml
triggers:
  - "on": frost_night
    every: "R/1970-01-01T07:00:00Z/P1D"
    layer: frost_night
    notify: [{ to: "mailto:grower@example.com", message: "Frost last night in the vineyard: check the shoots." }]
```

In the editor the same trigger is two steps beside the rest of the twin: a **Schedule** and a
**Notify**. Open `frost_alarm_vineyard` and click **Notify**: you set who receives the message and
its words, and **Save and tick now** tests it without waiting for 7:00.

![The frost_alarm_vineyard example with the Notify step selected: it fires on frost_night each day and sends the message to an address](../images/tutorial-live-notify.webp)

Click **Schedule** to change when it fires. It takes `monday 07:00` or an ISO 8601 repeating interval.

![The Schedule step selected, showing its When field](../images/tutorial-live-schedule.webp)

- `every` is the schedule (`monday 07:00`, or an ISO 8601 repeating interval as above).
- `notify` sends a message by email, MQTT, an HTTP POST, or Telegram. Email goes through the SMTP
  server named in `AGROTWIN_SMTP_HOST` (and `_PORT`, `_USERNAME`, `_PASSWORD`, `_FROM`);
  Telegram through `AGROTWIN_TELEGRAM_TOKEN`. A hook URL that is a secret is written
  `to: ${AGROTWIN_HOOK_<NAME>}` and read from that variable, so it never sits in the twin. Messages
  that could not be sent are retried for a day.
- A trigger can also **write a file** (a Shapefile, KML or ISOXML prescription) into a folder next
  to the twin on a schedule: the nitrogen example writes its rates every Monday.

Three steps help triggers say what you mean: **Persistence** (1 only where something has held for
a time), **Hysteresis switch** (on at one value, off at another) and **Change detection**.

### Safe by default

A twin file may come from anyone, so a running twin is cautious: its triggers write only in the
twin's folder (and folders you allow with `--allow-write DIR`), and drive only devices you allow
(`--allow-device host:port`, or `AGROTWIN_DEVICES`).

## Runs: one twin, many fields

A twin is the recipe. A **run** is the recipe over one field, with values of its own.

In the editor press **Runs** beside the twin's name, type a name (`north_block`) and draw its plot
or change its settings. With a run on show, the plot and the settings are its own, while the steps
stay the twin's for every run. Each run keeps its own readings, its own trigger state and its own
service:

```sh
agrotwin runs new north_block --twin olives.twin.yaml plot=@north.geojson sowing=2026-03-01
agrotwin runs list
agrotwin run ~/agrotwin/runs/north_block
```

A run is the file `~/agrotwin/runs/<name>/run.yaml`: which twin, and a `set:` with the values it
changes.


![One twin feeds three runs: maize in the north, olives by the river, vines on the hill, each with its own plot, dates and results](../images/tutorial-concept-runs.svg)

**Example.** One olive twin, three orchards: make a run per orchard with its own plot
(`plot=@north.geojson`) and leave every step alone. Fix the recipe once and all three change.

## Share

The house icon in the editor is **agrotwin cloud**, a free hub of the community's twins and flows.

- **Browse and open** without an account. Opening a twin makes it your own copy.
- **Sign in with Google** to publish, sync, rate and comment. A twin you publish is private until
  you click the lock to make it public.
- **Sync** marks each twin *only here*, *only in the cloud*, *in sync* or *changed*. Every save is
  kept, so you can go back to an earlier version.
- **Cloud off.** `agrotwin cloud disable` turns the hub off; `agrotwin cloud enable` turns it back on.


The house icon opens the hub. Every example that comes with agrotwin is listed there and runs
without an account:

![The agrotwin flows hub, listing the examples that come with agrotwin, each with its topic and one line of what it does](../images/tutorial-live-hub.webp)

![The four sync states: only here, only in the cloud, in sync, changed](../images/tutorial-live-sync.svg)

### Why opening a shared twin is safe

![A shared twin is only text; it runs on your computer, with your own keys, and Python runs in the OS sandbox](../images/tutorial-live-safe.svg)

- A twin or flow is **text**. Opening one runs nothing.
- It names the keys it needs; it never contains them. Your keys and your fields' data stay on
  your computer, and twins always run locally.
- **Python** inside a twin runs only in the operating system's sandbox: no network, no files
  written, no environment.
- **Functions** you install (see [Plugins](06-plugins.md)) are never inside a shared twin: a twin
  names a function by its id, and you choose whether to have it.

The full design is in [Sharing](../SHARING.md).

## From a program

The same engine is behind the Python binding:

```python
from agrotwin import Twin

tw = Twin.load("field.twin.yaml")
out = tw.run(tw["mean_ndvi"])
rows, cols, values, times = out["mean_ndvi"]
```

Because the twin is a graph file, you can also have a coding assistant build it: `agrotwin
workspace` prepares a folder where it can add steps with `agrotwin ops` and `agrotwin check`, and
the editor's **Console** tab opens a terminal there.

---

Next: **[Plugins](06-plugins.md)**.
