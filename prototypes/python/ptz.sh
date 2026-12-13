#!/usr/bin/env bash
set -euo pipefail

ENV_FILE="${CAM_ENV:-$HOME/.config/wifi_cam.env}"
CAM_IP="${CAM_IP:-192.0.2.10}"

usage() {
  cat <<'EOF'
Uso:
  ./ptz.sh up|down|left|right [speed]        pulso corto con auto-stop
  ./ptz.sh move DIR [speed] [segundos]       movimiento continuo y stop
  ./ptz.sh stop                              detener motores
  ./ptz.sh home                              ir a posición home (preset 0)
  ./ptz.sh goto|set|clear N                  presets (0-255)
  ./ptz.sh auto                              crucero horizontal
  ./ptz.sh zoom-in|zoom-out|focus-near|focus-far

speed: 1-63 (default 20)
EOF
  exit 1
}

[[ $# -ge 1 ]] || usage

if [[ ! -r "$ENV_FILE" ]]; then
  echo "Falta $ENV_FILE con CAM_USER y CAM_PASS" >&2
  exit 1
fi

set -a
# shellcheck disable=SC1090
. "$ENV_FILE"
set +a

if [[ -z "${CAM_USER:-}" || -z "${CAM_PASS:-}" ]]; then
  echo "CAM_USER/CAM_PASS vacíos en $ENV_FILE" >&2
  exit 1
fi

TOKEN="$(printf '%s:%s' "$CAM_USER" "$CAM_PASS" | base64 -w0)"
BASE="http://${CAM_IP}/cgi-bin/hi3510"

clamp_speed() {
  local s="${1:-20}"
  [[ "$s" =~ ^[0-9]+$ ]] || { echo "speed inválido: $s" >&2; exit 1; }
  (( s < 1 )) && s=1
  (( s > 63 )) && s=63
  printf '%s' "$s"
}

check() {
  local body="$1"
  if [[ "${body,,}" != *success* || "${body,,}" == *error* ]]; then
    echo "Cámara rechazó el comando: $body" >&2
    exit 1
  fi
  printf '%s\n' "$body"
}

ptz_act() {
  local act="$1" step="$2" speed="$3" body
  body="$(curl -fsS -H "Authorization: Basic $TOKEN" \
    "${BASE}/ptzctrl.cgi?-step=${step}&-act=${act}&-speed=${speed}")"
  check "$body"
}

preset() {
  local act="$1" number="$2" extra="${3:-}" body
  [[ "$number" =~ ^[0-9]+$ ]] && (( number <= 255 )) || {
    echo "preset inválido: $number" >&2
    exit 1
  }
  body="$(curl -fsS -H "Authorization: Basic $TOKEN" \
    "${BASE}/preset.cgi?-act=${act}&-number=${number}${extra}")"
  check "$body"
}

cmd="$1"
case "$cmd" in
  up|down|left|right)
    ptz_act "$cmd" 1 "$(clamp_speed "${2:-20}")"
    ;;
  move)
    dir="${2:-}"
    [[ "$dir" =~ ^(up|down|left|right)$ ]] || usage
    speed="$(clamp_speed "${3:-20}")"
    secs="${4:-1}"
    [[ "$secs" =~ ^[0-9]+([.][0-9]+)?$ ]] || { echo "segundos inválido: $secs" >&2; exit 1; }
    trap 'ptz_act stop 0 "$speed" >/dev/null 2>&1 || true' EXIT INT TERM
    ptz_act "$dir" 0 "$speed" >/dev/null
    sleep "$secs"
    ptz_act stop 0 "$speed"
    trap - EXIT INT TERM
    ;;
  stop)
    ptz_act stop 0 "$(clamp_speed "${2:-20}")"
    ;;
  home)
    preset goto 0
    ;;
  goto)
    preset goto "${2:?falta número de preset}"
    ;;
  set)
    preset set "${2:?falta número de preset}" "&-status=1"
    ;;
  clear)
    preset set "${2:?falta número de preset}" "&-status=0"
    ;;
  auto)
    ptz_act auto 0 "$(clamp_speed "${2:-20}")"
    ;;
  zoom-in)
    ptz_act zoomin 1 "$(clamp_speed "${2:-20}")"
    ;;
  zoom-out)
    ptz_act zoomout 1 "$(clamp_speed "${2:-20}")"
    ;;
  focus-near)
    ptz_act focusin 1 "$(clamp_speed "${2:-20}")"
    ;;
  focus-far)
    ptz_act focusout 1 "$(clamp_speed "${2:-20}")"
    ;;
  *)
    usage
    ;;
esac
