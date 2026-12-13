#!/usr/bin/env bash
set -euo pipefail

HERE="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
SECONDS_ARG=""

if [[ "${1:-}" == "--seconds" ]]; then
  SECONDS_ARG="${2:-}"
  shift 2
  if ! [[ "$SECONDS_ARG" =~ ^[0-9]+$ ]]; then
    echo "Uso: ./capture-playback.sh [--seconds N] [salida.mp4]" >&2
    exit 2
  fi
fi

OUT="${1:-$HOME/Videos/cam-playback-$(date +%Y%m%d-%H%M%S).mp4}"
mkdir -p "$(dirname "$OUT")"

for cmd in node python3 ffmpeg; do
  command -v "$cmd" >/dev/null || { echo "Falta $cmd" >&2; exit 1; }
done
[[ -f "$HERE/tools/capture_ws.js" ]] || { echo "Falta tools/capture_ws.js" >&2; exit 1; }
[[ -f "$HERE/tools/ws_to_mp4.py" ]] || { echo "Falta tools/ws_to_mp4.py" >&2; exit 1; }

TMP="$(mktemp -d /tmp/cam-ws-XXXXXX)"
chmod 700 "$TMP"
CHILD=""

cleanup() {
  if [[ -n "$CHILD" ]] && kill -0 "$CHILD" 2>/dev/null; then
    kill -TERM "$CHILD" 2>/dev/null || true
    wait "$CHILD" 2>/dev/null || true
  fi
  CHILD=""
  if [[ "${KEEP_RAW:-0}" == "1" ]]; then
    echo "Crudos conservados en: $TMP" >&2
  else
    rm -rf "$TMP"
  fi
}

on_signal() {
  cleanup
  exit 130
}

trap cleanup EXIT
trap on_signal INT TERM

node "$HERE/tools/capture_ws.js" "$TMP" &
CHILD=$!
sleep 1
if ! kill -0 "$CHILD" 2>/dev/null; then
  wait "$CHILD" || true
  echo "La captura no arrancó. Revisá playwright-core/Chromium." >&2
  exit 1
fi

cat <<'EOF'
Chromium abierto.

1) Inicia sesión en https://v.dvr163.com/
2) Abre Playback, elegí cámara/fecha y reproducí el tramo.
3) Volvé a esta terminal.
EOF

if [[ -n "$SECONDS_ARG" ]]; then
  echo "Capturando $SECONDS_ARG segundos..."
  sleep "$SECONDS_ARG"
else
  read -r -p "Enter para detener y generar el MP4..." _
fi

kill -TERM "$CHILD" 2>/dev/null || true
wait "$CHILD" 2>/dev/null || true
CHILD=""

python3 "$HERE/tools/ws_to_mp4.py" "$TMP" "$OUT"
echo "MP4: $OUT"
