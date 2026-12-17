#!/usr/bin/env python3
import argparse
import os
import signal
import subprocess
import struct
import sys
import time
import urllib.error
import urllib.request
import base64

from live_demux import (
    Clock,
    is_adts,
    load_env,
    parse_sdp,
    read_exact,
    rtp_payload,
    video_to_annexb,
)
from ts_mux import TSMuxer


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--stream", default="12")
    parser.add_argument("--no-audio", action="store_true")
    parser.add_argument("--rtp-clock", type=int, default=1000000)
    parser.add_argument("--env", default=os.environ.get("CAM_ENV", os.path.expanduser("~/.config/wifi_cam.env")))
    parser.add_argument("--title", default="WiFi camera")
    parser.add_argument("--test", action="store_true")
    parser.add_argument("--seconds", type=int, default=5)
    args = parser.parse_args()

    env = load_env(args.env) if os.path.exists(args.env) else {}
    user = os.environ.get("CAM_USER", env.get("CAM_USER", ""))
    password = os.environ.get("CAM_PASS", env.get("CAM_PASS", ""))
    host = os.environ.get("CAM_IP", env.get("CAM_IP", "192.0.2.10"))
    if not user or not password:
        print(f"Missing CAM_USER/CAM_PASS in {args.env}", file=sys.stderr)
        return 1

    url = f"http://{host}/livestream/{args.stream}"
    token = base64.b64encode(f"{user}:{password}".encode()).decode()
    request = urllib.request.Request(url, headers={"Authorization": f"Basic {token}"})
    try:
        response = urllib.request.urlopen(request, timeout=10)
    except urllib.error.HTTPError as err:
        print(f"HTTP {err.code} at {url}", file=sys.stderr)
        return 1
    except urllib.error.URLError as err:
        print(f"Could not connect: {err.reason}", file=sys.stderr)
        return 1

    try:
        video_pt, audio_pt = parse_sdp(response)
    except EOFError as err:
        print(f"Invalid stream: {err}", file=sys.stderr)
        response.close()
        return 1

    if video_pt is None:
        print("The stream does not announce H264 video", file=sys.stderr)
        response.close()
        return 1

    use_audio = audio_pt is not None and not args.no_audio
    if args.test:
        player_cmd = [
            "ffmpeg", "-hide_banner", "-loglevel", "warning",
            "-probesize", "1000000", "-analyzeduration", "1000000",
            "-f", "mpegts", "-i", "pipe:0",
            "-t", str(args.seconds), "-f", "null", "-",
        ]
    else:
        player_cmd = [
            "ffplay", "-hide_banner", "-loglevel", "warning",
            "-probesize", "1000000", "-analyzeduration", "1000000",
            "-fflags", "nobuffer", "-flags", "low_delay",
            "-window_title", args.title,
            "-f", "mpegts", "-i", "pipe:0",
        ]

    try:
        player = subprocess.Popen(player_cmd, stdin=subprocess.PIPE)
    except OSError as err:
        print(f"Could not start the player: {err}", file=sys.stderr)
        response.close()
        return 1

    started = time.monotonic()
    muxer = TSMuxer(player.stdin.fileno(), audio=use_audio)
    muxer.write_tables()
    clock = Clock(args.rtp_clock, started)
    stopped = False

    def stop(_signum=None, _frame=None):
        nonlocal stopped
        stopped = True

    signal.signal(signal.SIGINT, stop)
    signal.signal(signal.SIGTERM, stop)

    video_frames = 0
    audio_frames = 0
    last_tables = started

    try:
        while not stopped:
            if player.poll() is not None:
                break
            header = read_exact(response, 8)
            if header[0] != 0x24:
                print(f"Invalid frame: 0x{header[0]:02x}", file=sys.stderr)
                break
            size = struct.unpack(">I", header[4:8])[0]
            if size == 0:
                continue
            packet = read_exact(response, size)
            pt, payload, timestamp = rtp_payload(packet)
            now = time.monotonic()
            if pt == video_pt and payload:
                pts = int(clock.seconds(timestamp, now) * 90000)
                muxer.write_video(video_to_annexb(payload), pts)
                video_frames += 1
            elif use_audio and pt == audio_pt and payload and is_adts(payload):
                pts = int(clock.seconds(timestamp, now) * 90000)
                muxer.write_audio(payload, pts)
                audio_frames += 1
            if now - last_tables >= 1:
                muxer.write_tables()
                last_tables = now
    except (EOFError, BrokenPipeError, OSError) as err:
        if not stopped:
            print(f"Stream interrupted: {err}", file=sys.stderr)
    finally:
        try:
            player.stdin.close()
        except OSError:
            pass
        try:
            player.wait(timeout=5)
        except subprocess.TimeoutExpired:
            player.terminate()
            try:
                player.wait(timeout=5)
            except subprocess.TimeoutExpired:
                player.kill()
        response.close()

    print(f"video={video_frames} audio={audio_frames}", file=sys.stderr)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
