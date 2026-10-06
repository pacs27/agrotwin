# agrotwin

Agronomic digital twins built on **layers**: data with a variable, units, a place and a time,
combined through formulas, rules and AI models, and sent out as GeoJSON, COG, ISOXML, Modbus or
an API.

> Everything is a variable, at a place and a time. You ask for variables; the system works out
> how to get, align and compute them.

## Try it

```
uvx agrotwin app
```

opens the editor in your browser on `~/agrotwin`, the folder where your twins, flows and
functions live. To keep it installed: `uv tool install agrotwin` (or `pipx install agrotwin`).

The wheels carry GDAL, PROJ, GEOS and the editor, so nothing else needs installing: Linux
(x86_64, aarch64; glibc 2.39 or newer: Ubuntu 24.04, Debian 13, Fedora 40) and macOS on Apple Silicon (14 or newer). Shared models
from HuggingFace (`uses: hf://...`) need `uv tool install "agrotwin[hub]"`.

## Run a twin as a service

```
agrotwin run field.twin.yaml          # answers its endpoints, ticks its triggers
docker run -p 8766:8766 -v "$PWD:/twin" -e AGROTWIN_TOKEN=... ghcr.io/pacs27/agrotwin
```

## Use it from Python

```python
import agrotwin
```

`Twin` and `Layer` build a graph; the Rust engine checks, plans and runs it. The design, the
examples and the twin format are in the [repository](https://github.com/pacs27/agrotwin).

Apache-2.0.
