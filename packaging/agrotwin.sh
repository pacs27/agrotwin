#!/bin/sh
# The `agrotwin` command `install.sh` installs: agrotwin in its Docker image.
#   agrotwin              the editor in your browser, on ~/agrotwin (Ctrl-C stops)
#   agrotwin <command>    any other command (`agrotwin run field.twin.yaml`), on this folder
set -eu
HOME_DIR="${AGROTWIN_HOME:-$HOME/agrotwin}"
mkdir -p "$HOME_DIR"
docker info >/dev/null 2>&1 || {
  echo "Docker is not running: start it and run agrotwin again."
  exit 1
}

if [ $# -gt 0 ] && [ "$1" != "app" ]; then
  exec docker run --rm -i --init -v "$HOME_DIR:/home/agrotwin/agrotwin" -v "$PWD:/twin" agrotwin "$@"
fi

# `agrotwin app` listens on the container's 127.0.0.1 only; socat carries this computer's
# 127.0.0.1:8765 (the editor) and 127.0.0.1:8766 (the twins it runs) to it, so they are
# reachable from here and from nowhere else. socat listens on ports of its own so that 8766
# stays free for the running twins.
docker rm -f agrotwin-app >/dev/null 2>&1 || true
(
  for _ in $(seq 120); do
    if curl -fs -o /dev/null --max-time 2 http://127.0.0.1:8765/; then
      if command -v open >/dev/null 2>&1; then open http://127.0.0.1:8765/; else xdg-open http://127.0.0.1:8765/ >/dev/null 2>&1 || true; fi
      break
    fi
    sleep 1
  done
) &
exec docker run --rm -i --init --name agrotwin-app -p 127.0.0.1:8765:18765 -p 127.0.0.1:8766:18766 \
  -v "$HOME_DIR:/home/agrotwin/agrotwin" --entrypoint sh agrotwin \
  -c "socat TCP-LISTEN:18765,fork,reuseaddr TCP:127.0.0.1:8765 & socat TCP-LISTEN:18766,fork,reuseaddr TCP:127.0.0.1:8766 & exec agrotwin app --port 8765 --no-browser"
