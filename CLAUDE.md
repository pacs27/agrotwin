<!-- # agrotwin -->

Declarative agronomic digital twin. Data are **layers** (variable, units, domain, resolution, frequency) that combine through formulas, rules and AI models and leave through sinks (GeoJSON, COG, ISOXML, Modbus, APIs).

> Everything is a variable, at a place and a time. You ask for variables; the system works out how to get, align and compute them.

A twin is a graph of single-purpose nodes (Twin IR, serialized as `.twin.yaml`) executed by one Rust engine; the Python, JS, CLI and web clients are thin layers over it.

Design in `docs/DESIGN.md` and `docs/` (`README.md` is the landing page); build order in `docs/EXECUTION_PLAN.md`. Run `just check` before every commit. Everything in the repo is written in English.
