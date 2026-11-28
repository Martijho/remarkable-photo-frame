#!/usr/bin/env bash
# Build rmjcd and install it as an AppLoad app on a reMarkable 2.
#
# Requires xovi + AppLoad on the tablet (they provide the qtfb display server).
#
# Usage:
#   ./deploy.sh                     # deploy over USB (default: root@10.11.99.1)
#   REMARKABLE_HOST=192.168.x.x ./deploy.sh

set -euo pipefail

HOST="${REMARKABLE_HOST:-10.11.99.1}"
APP_DIR="/home/root/xovi/exthome/appload/rmjcd"
TARGET="armv7-unknown-linux-musleabihf"
BIN="target/${TARGET}/release/rmjcd"

echo "Building ${TARGET} release binary ..."
cargo build --release --target "${TARGET}"

echo "Installing to root@${HOST}:${APP_DIR} ..."
ssh "root@${HOST}" "mkdir -p ${APP_DIR}"
# Upload under a temporary name and rename: a running binary can't be
# overwritten in place ("text file busy"), but it can be replaced by rename.
scp "${BIN}" "root@${HOST}:${APP_DIR}/rmjcd.new"
scp appload/external.manifest.json appload/icon.png "root@${HOST}:${APP_DIR}/"
ssh "root@${HOST}" "chmod +x ${APP_DIR}/rmjcd.new && mv -f ${APP_DIR}/rmjcd.new ${APP_DIR}/rmjcd"

# Copy .env if it exists locally (the binary reads the .env next to itself)
if [[ -f .env ]]; then
  scp .env "root@${HOST}:${APP_DIR}/.env"
  echo ".env copied"
else
  echo "No .env found locally — defaults will be used until you pick a source in the app."
fi

echo ""
echo "Done. Open AppLoad on the tablet and start \"Photo Slideshow\"."
echo "(Reload AppLoad's app list if it doesn't show up.)"
