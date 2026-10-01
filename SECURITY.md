# Security

## Reporting a vulnerability

Do not open a public issue. Use GitHub's **private security advisories** (*Security* tab → *Report a vulnerability*) and you will get a reply as soon as possible.

## Scope

Of particular interest: code execution when loading shared flows or models (`.twin.yaml`, plugins, ONNX/pickle), leaked connector keys, and field outputs (`modbus`, `isoxml`) that act on machinery.

## Supported versions

The project is in the design phase; there are no supported releases yet.
