# Native plugins for the Docker image (Linux, and so Windows)

Where agrotwin runs from `install.cmd` (Windows) or `install.sh` (Linux and macOS with Docker),
it runs **in a Linux container**. A native plugin read from `~/agrotwin/plugins/<name>/` must
therefore be a Linux library (`.so`) built for the container's processor, whatever the computer
around it is. This page builds one and installs it. For the general ways to share a plugin, see
[SHARING_PLUGINS.md](SHARING_PLUGINS.md); for writing one, [WRITING_PLUGINS.md](WRITING_PLUGINS.md).

## What the image gives a plugin

- Debian 13 (trixie), glibc 2.41, and the processor of the computer: `x86_64` on most Windows
  PCs, `arm64` on Apple Silicon and some Windows ones.
- `libgdal36` (GDAL 3.10) and the system PROJ, with `PROJ_DATA=/usr/share/proj`. A plugin built
  with the `gdal` feature uses them. The GDAL inside the Python wheel has other library names and
  is not shared with a plugin.

## Build the library

Build in Debian 13 so the library is made against the same glibc and GDAL as the image. A
`Dockerfile` for the builder:

```dockerfile
FROM debian:trixie
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
      build-essential ca-certificates cmake curl git pkg-config libclang-dev libgdal-dev libgeos-dev \
 && rm -rf /var/lib/apt/lists/*
ENV CARGO_HOME=/usr/local/cargo RUSTUP_HOME=/usr/local/rustup PATH=/usr/local/cargo/bin:$PATH
RUN curl -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain 1.90.0
```

```
docker build --platform linux/amd64 -t plugin-builder .
docker run --rm --platform linux/amd64 \
  -v ~/agrotwin:/home/u/agrotwin \
  -v /path/to/agrotwin-repo:/home/u/projects/agrotwin \
  -v plugin-target:/cache -e CARGO_TARGET_DIR=/cache/target \
  -w /home/u/agrotwin/plugins/<name> plugin-builder cargo build --release
```

- Mount whatever the plugin's `Cargo.toml` has path dependencies on at the same relative place
  (here, the agrotwin repository for `agrotwin-engine`).
- `CARGO_TARGET_DIR` keeps the Linux build apart from a `target/` built on the host.
- `--platform linux/amd64` builds for Windows PCs from an Apple Silicon Mac (emulated, a few
  minutes); leave it out, or use `linux/arm64`, to build for the machine you are on.
- The result is `plugin-target:/target/release/lib<crate>.so`.

## Make the zip

Copy the library out of the volume and zip it as `<name>/<library>`:

```
mkdir -p out/<name>
docker run --rm -v plugin-target:/cache -v "$PWD/out/<name>":/out alpine \
  cp /cache/target/release/lib<crate>.so /out/
(cd out && zip -r <name>-linux-x86_64.zip <name>)
```

(`agrotwin plugin pack <name>` makes the same zip from a folder that already holds the library; the
folder inside the zip must be the plugin's name, with only `.so` files in it.)

## Install it where agrotwin runs

On the other person's computer, once, after pulling the agrotwin version whose `Dockerfile` has
`libgdal36`:

```
install.cmd                                  # Windows; ./install.sh elsewhere: rebuilds the image
agrotwin plugin add <name>-linux-x86_64.zip  # from the folder that holds the zip
```

Restart agrotwin (close the terminal running `agrotwin` and run it again) and check:

```
agrotwin plugin list         # <name> is on
agrotwin ops                 # its ops are listed
```

`agrotwin plugin add` runs in the container with the current folder mounted, so the zip must be in
the folder where the command is run. A native library runs with the permissions of the program:
install ones only from people you trust.

## When it does not load

| Symptom | Cause | Fix |
| --- | --- | --- |
| the library does not load and the error names `libgdal` | the image predates `libgdal36` | run `install.cmd` / `./install.sh` again |
| `GDAL cannot read the CRS` and a `proj.db ... DATABASE.LAYOUT.VERSION` line | two PROJ databases | the image sets `PROJ_DATA=/usr/share/proj`; a custom `-e PROJ_DATA=...` overrides it |
| the library does not load (wrong architecture) | the zip is for the other processor | build the other platform (`x86_64` or `arm64`) |
| the engine refuses the plugin, saying the protocol differs | the plugin was built against another agrotwin | rebuild it against the agrotwin the person runs |
