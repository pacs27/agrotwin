#!/bin/sh
# Installs agrotwin on macOS or Linux with one command: `./install.sh` from this folder.
# It downloads the released image (the engine, GDAL and the editor inside; no Rust or Python
# needed here) and puts the command `agrotwin` in ~/.local/bin. Running it again updates agrotwin.
# `./install.sh --build` builds the image from this folder instead (it compiles the engine).
set -eu
cd "$(dirname "$0")"

command -v docker >/dev/null 2>&1 || {
  echo "agrotwin needs Docker: install Docker Desktop (https://www.docker.com/products/docker-desktop/) or Docker Engine, and run ./install.sh again."
  exit 1
}
docker info >/dev/null 2>&1 || {
  echo "Docker is installed but not running: start it, wait until it says it is running, and run ./install.sh again."
  exit 1
}

IMAGE=ghcr.io/pacs27/agrotwin:latest
if [ "${1:-}" = "--build" ]; then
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
cp packaging/agrotwin.sh "$BIN/agrotwin"
chmod +x "$BIN/agrotwin"

echo
echo "agrotwin is installed. Run \`agrotwin\` in any terminal to open it in your browser."
echo "Your twins, flows and functions live in $HOME/agrotwin."
case ":$PATH:" in
  *":$BIN:"*) ;;
  *) echo "Add $BIN to your PATH first: echo 'export PATH=\"\$HOME/.local/bin:\$PATH\"' >> ~/.profile (then open a new terminal)." ;;
esac
