#!/bin/sh
# Installs agrotwin on macOS or Linux with one command, from a clone (`./install.sh`) or
# without one:
#
#   curl -fsSL https://raw.githubusercontent.com/pacs27/agrotwin/main/install.sh | sh
#
# It downloads the released image (the engine, GDAL and the editor inside; no Rust or Python
# needed here) and puts the command `agrotwin` in ~/.local/bin. Running it again updates agrotwin.
# `./install.sh --build` builds the image from this folder instead (it compiles the engine).
set -eu
RAW=https://raw.githubusercontent.com/pacs27/agrotwin/main
# Run from a clone, the files next to this script are used; piped to sh, they are downloaded.
if [ -f "$0" ] && [ -f "$(dirname "$0")/packaging/agrotwin.sh" ]; then
  cd "$(dirname "$0")"
  CLONE=1
else
  CLONE=0
fi

command -v docker >/dev/null 2>&1 || {
  echo "agrotwin needs Docker: install Docker Desktop (https://www.docker.com/products/docker-desktop/) or Docker Engine, and run the installer again."
  exit 1
}
docker info >/dev/null 2>&1 || {
  echo "Docker is installed but not running: start it, wait until it says it is running, and run the installer again."
  exit 1
}

IMAGE=ghcr.io/pacs27/agrotwin:latest
if [ "${1:-}" = "--build" ]; then
  [ "$CLONE" = 1 ] || {
    echo "--build needs the source: git clone https://github.com/pacs27/agrotwin.git, then ./install.sh --build in it."
    exit 1
  }
  docker buildx version >/dev/null 2>&1 || {
    echo "Docker's buildx plugin is missing: install or update it (Docker Desktop ships it; on Linux, the docker-buildx package) and run ./install.sh --build again."
    exit 1
  }
  echo "Building agrotwin (this takes a while: it compiles the engine)..."
  DOCKER_BUILDKIT=1 docker build -t agrotwin . || {
    echo "The build failed: the lines above say why."
    exit 1
  }
else
  echo "Downloading agrotwin ($IMAGE)..."
  docker pull "$IMAGE" || {
    echo "The download failed: the lines above say why. ./install.sh --build builds the image here instead."
    exit 1
  }
  docker tag "$IMAGE" agrotwin
fi

BIN="$HOME/.local/bin"
mkdir -p "$BIN"
if [ "$CLONE" = 1 ]; then
  cp packaging/agrotwin.sh "$BIN/agrotwin"
else
  curl -fsSL "$RAW/packaging/agrotwin.sh" -o "$BIN/agrotwin" || {
    echo "Could not download $RAW/packaging/agrotwin.sh"
    exit 1
  }
fi
chmod +x "$BIN/agrotwin"

echo
echo "agrotwin is installed. Run \`agrotwin\` in any terminal to open it in your browser."
echo "Your twins, flows and functions live in $HOME/agrotwin."
case ":$PATH:" in
  *":$BIN:"*) ;;
  *) echo "Add $BIN to your PATH first: echo 'export PATH=\"\$HOME/.local/bin:\$PATH\"' >> ~/.profile (then open a new terminal)." ;;
esac
