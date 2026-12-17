#!/usr/bin/env bash
set -euo pipefail

ENV_FILE="${CAM_ENV:-$HOME/.config/wifi_cam.env}"
CAM_IP="${CAM_IP:-192.0.2.10}"
OUT="${1:-snapshot-$(date +%Y%m%d-%H%M%S).jpg}"

if [[ ! -r "$ENV_FILE" ]]; then
  echo "Missing $ENV_FILE with CAM_USER and CAM_PASS" >&2
  exit 1
fi

set -a
# shellcheck disable=SC1090
. "$ENV_FILE"
set +a

if [[ -z "${CAM_USER:-}" || -z "${CAM_PASS:-}" ]]; then
  echo "CAM_USER/CAM_PASS empty in $ENV_FILE" >&2
  exit 1
fi

TOKEN="$(printf '%s:%s' "$CAM_USER" "$CAM_PASS" | base64 -w0)"

curl -fsS -H "Authorization: Basic $TOKEN" \
  "http://${CAM_IP}/snapshot" -o "$OUT"

printf '%s\n' "$OUT"
