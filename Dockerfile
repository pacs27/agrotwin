# syntax=docker/dockerfile:1
# The Linux wheel, and an image that runs a twin as a service. The release workflow and a local
# build use this same file:
#
#   docker build --target wheel --output dist .     # dist/agrotwin-*-manylinux_*.whl
#   docker build -t agrotwin .                       # the image (`agrotwin run`)
#   docker run -p 8766:8766 -v "$PWD:/twin" -e AGROTWIN_TOKEN=... agrotwin
#
# The wheel is built on Ubuntu 24.04 with its GDAL, PROJ and GEOS copied in (`auditwheel`), so it
# installs on any Linux with glibc 2.39 or newer (Ubuntu 24.04, Debian 13, Fedora 40 and later).
# Not older: the ONNX Runtime `ort` links in statically is built against glibc 2.38.

FROM ubuntu:24.04 AS build
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update \
 && apt-get install -y --no-install-recommends build-essential ca-certificates cmake curl git \
      pkg-config libclang-dev libgdal-dev libgeos-dev patchelf \
 && rm -rf /var/lib/apt/lists/*
# Node for the web editor, with the pnpm web/package.json pins; uv for Python.
COPY --from=node:22-bookworm-slim /usr/local/bin/node /usr/local/bin/node
COPY --from=node:22-bookworm-slim /usr/local/lib/node_modules /usr/local/lib/node_modules
COPY web/package.json /tmp/package.json
RUN ln -s ../lib/node_modules/npm/bin/npm-cli.js /usr/local/bin/npm \
 && npm install -g "$(node -p "require('/tmp/package.json').packageManager")"
COPY --from=ghcr.io/astral-sh/uv:0.10.4 /uv /uvx /usr/local/bin/
# Rust: the toolchain rust-toolchain.toml pins is installed on first use.
ENV CARGO_HOME=/usr/local/cargo RUSTUP_HOME=/usr/local/rustup PATH=/usr/local/cargo/bin:$PATH
RUN curl -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain none
WORKDIR /src
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,id=agrotwin-target-ubuntu-24.04,target=/src/target \
    --mount=type=cache,target=/root/.cache \
    uv run --no-project --python 3.12 bindings/python/wheel.py --out /dist

FROM scratch AS wheel
COPY --from=build /dist/ /

# `agrotwin run` on the twin mounted at /twin. Other computers reach it, so it needs a token
# (`AGROTWIN_TOKEN`); a `code/python@1` node needs the container run with `--privileged` or
# a seccomp profile that lets bubblewrap make its sandbox.
FROM python:3.12-slim-trixie AS app
# libexpat is one of the libraries manylinux expects every Linux to have, so the wheel does not
# carry it; a slim image lacks it. libgdal36 is for the plugins read from a folder (a native
# library cannot use the GDAL the wheel carries under other names). socat lets the launcher
# `install.cmd` installs reach `agrotwin app`, which listens only on the container's 127.0.0.1
# (its console is a shell).
RUN apt-get update \
 && apt-get install -y --no-install-recommends bubblewrap libexpat1 libgdal36 socat \
 && rm -rf /var/lib/apt/lists/*
RUN --mount=from=build,source=/dist,target=/dist pip install --no-cache-dir /dist/*.whl
RUN useradd --create-home agrotwin
USER agrotwin
ENV AGROTWIN_HOME=/home/agrotwin/agrotwin
# One PROJ database for the wheel and for the plugins' GDAL: the system's is the newer.
ENV PROJ_DATA=/usr/share/proj
WORKDIR /twin
EXPOSE 8766
ENTRYPOINT ["agrotwin"]
CMD ["run", "/twin/field.twin.yaml", "--host", "0.0.0.0"]
