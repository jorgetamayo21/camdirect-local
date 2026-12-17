#!/usr/bin/env bash
set -euo pipefail

ENV_FILE="${CAM_ENV:-$HOME/.config/wifi_cam.env}"
CAM_IP="${CAM_IP:-192.0.2.10}"
STREAM="${1:-11}"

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

exec ffplay -loglevel warning -fflags nobuffer -flags low_delay \
  -window_title "TOTACAM1 / stream ${STREAM}" \
  -headers "Authorization: Basic $TOKEN" \
  "http://${CAM_IP}/livestream/${STREAM}"
