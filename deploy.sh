#!/usr/bin/env bash
# Deploy rmjcd to a reMarkable 2 over USB or WiFi SSH.
#
# Usage:
#   ./deploy.sh                     # deploy over USB (default: root@10.11.99.1)
#   REMARKABLE_HOST=192.168.x.x ./deploy.sh

set -euo pipefail

HOST="${REMARKABLE_HOST:-10.11.99.1}"
REMOTE_DIR="/home/root/rmjcd"

echo "Deploying to root@${HOST}:${REMOTE_DIR} ..."

# Copy source
rsync -avz --delete \
  src/rmjcd/ \
  "root@${HOST}:${REMOTE_DIR}/"

# Copy .env if it exists locally
if [[ -f .env ]]; then
  rsync -avz .env "root@${HOST}:${REMOTE_DIR}/.env"
  echo ".env copied"
else
  echo "No .env found locally — make sure one exists on the device at ${REMOTE_DIR}/.env"
fi

# Install Python deps on device
ssh "root@${HOST}" "pip3 install --quiet Pillow 2>/dev/null || opkg install python3-pillow"

echo ""
echo "Done. To run on the device:"
echo "  ssh root@${HOST}"
echo "  cd ${REMOTE_DIR} && source .env && python3 -m rmjcd.main"
