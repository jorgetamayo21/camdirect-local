#!/usr/bin/env python3
import argparse
import base64
import glob
import os
import re
import signal
import struct
import subprocess
import sys
import time
import urllib.error
import urllib.request

from ts_mux import TSMuxer


def load_env(path):
    data = {}
    with open(path, "r", encoding="utf-8") as fh:
        for raw in fh:
            line = raw.strip()
            if not line or line.startswith("#"):
                continue
            if line.startswith("export "):
                line = line[7:]
            if "=" not in line:
                continue
            key, value = line.split("=", 1)
            value = value.strip()
            if len(value) >= 2 and value[0] == value[-1] and value[0] in ("'", '"'):
                value = value[1:-1]
            data[key.strip()] = value
    return data


def read_exact(stream, size):
    chunks = []
    remaining = size
    while remaining > 0:
        chunk = stream.read(remaining)
        if not chunk:
            raise EOFError("stream cerrado")
        chunks.append(chunk)
        remaining -= len(chunk)
    return b"".join(chunks)


def parse_sdp(stream):
    lines = []
    while True:
        line = stream.readline()
        if not line:
            raise EOFError("sin cabecera SDP")
        if line in (b"\r\n", b"\n"):
            break
        lines.append(line.decode("latin1", "replace").strip())
    video_pt = None
    audio_pt = None
    for line in lines:
        match = re.match(r"m=(video|audio)\s+(\d+)\s+(\w+)/(\d+)", line)
        if not match:
            continue
        kind, pt, codec, _clock = match.groups()
        if kind == "video":
            video_pt = int(pt)
        elif kind == "audio" and codec.upper() in ("AAC", "MPEG4-GENERIC"):
            audio_pt = int(pt)
    return video_pt, audio_pt


def rtp_payload(packet):
    if len(packet) < 12:
        return None, None, None
    first = packet[0]
    pt = packet[1] & 0x7F
    timestamp = struct.unpack(">I", packet[4:8])[0]
    offset = 12 + 4 * (first & 0x0F)
    if first & 0x10:
        if len(packet) < offset + 4:
            return pt, None, timestamp
        ext_len = struct.unpack(">H", packet[offset + 2:offset + 4])[0]
        offset += 4 + 4 * ext_len
    if offset > len(packet):
        return pt, None, timestamp
    return pt, packet[offset:], timestamp


def avcc_to_annexb(payload):
    out = bytearray()
    pos = 0
    size = len(payload)
    while pos + 4 <= size:
        n = struct.unpack(">I", payload[pos:pos + 4])[0]
        if n == 0 or pos + 4 + n > size:
            return None
        out += b"\x00\x00\x00\x01"
        out += payload[pos + 4:pos + 4 + n]
        pos += 4 + n
    if pos != size:
        return None
    return bytes(out)


def video_to_annexb(payload):
    if payload.startswith(b"\x00\x00\x00\x01") or payload.startswith(b"\x00\x00\x01"):
        return payload
    converted = avcc_to_annexb(payload)
    if converted is not None:
        return converted
    return b"\x00\x00\x00\x01" + payload


def is_adts(payload):
    return len(payload) >= 2 and payload[0] == 0xFF and (payload[1] & 0xF0) == 0xF0


def clean_hls(out_dir):
    for pattern in ("live.m3u8", "live*.ts"):
        for path in glob.glob(os.path.join(out_dir, pattern)):
            try:
                os.unlink(path)
            except OSError:
                pass


class Clock:
    def __init__(self, rate, start):
        self.rate = rate
        self.start = start
        self.base = None
        self.base_time = 0.0

    def seconds(self, timestamp, now):
        if self.base is None:
            self.base = timestamp
            self.base_time = now - self.start
        delta = (timestamp - self.base) & 0xFFFFFFFF
        if delta > 0x80000000:
            delta -= 0x100000000
        return self.base_time + delta / self.rate


def start_ffmpeg(out_dir, ts_read):
    cmd = [
        "ffmpeg", "-hide_banner", "-loglevel", "warning", "-nostdin",
        "-fflags", "+genpts",
        "-probesize", "1000000", "-analyzeduration", "1000000",
        "-f", "mpegts", "-i", f"pipe:{ts_read}",
        "-map", "0:v:0", "-map", "0:a:0?",
        "-c", "copy",
        "-max_muxing_queue_size", "2048",
        "-f", "hls",
        "-hls_time", "2",
        "-hls_list_size", "6",
        "-hls_flags", "delete_segments+omit_endlist",
        "-hls_segment_filename", os.path.join(out_dir, "live%d.ts"),
        os.path.join(out_dir, "live.m3u8"),
    ]
    return subprocess.Popen(cmd, pass_fds=(ts_read,))


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--stream", default="12")
    parser.add_argument("--out", default=os.path.expanduser("~/.local/share/wifi_cam/hls"))
    parser.add_argument("--seconds", type=int, default=0)
    parser.add_argument("--no-audio", action="store_true")
    parser.add_argument("--rtp-clock", type=int, default=1000000)
    parser.add_argument("--env", default=os.environ.get("CAM_ENV", os.path.expanduser("~/.config/wifi_cam.env")))
    args = parser.parse_args()

    env = load_env(args.env) if os.path.exists(args.env) else {}
    user = os.environ.get("CAM_USER", env.get("CAM_USER", ""))
    password = os.environ.get("CAM_PASS", env.get("CAM_PASS", ""))
    host = os.environ.get("CAM_IP", env.get("CAM_IP", "192.0.2.10"))
    if not user or not password:
        print(f"Faltan CAM_USER/CAM_PASS en {args.env}", file=sys.stderr)
        return 1

    out_dir = os.path.abspath(args.out)
    os.makedirs(out_dir, mode=0o700, exist_ok=True)
    os.chmod(out_dir, 0o700)
    clean_hls(out_dir)

    url = f"http://{host}/livestream/{args.stream}"
    token = base64.b64encode(f"{user}:{password}".encode()).decode()
    request = urllib.request.Request(url, headers={"Authorization": f"Basic {token}"})
    try:
        response = urllib.request.urlopen(request, timeout=10)
    except urllib.error.HTTPError as err:
        print(f"HTTP {err.code} en {url}", file=sys.stderr)
        return 1
    except urllib.error.URLError as err:
        print(f"No se pudo conectar: {err.reason}", file=sys.stderr)
        return 1

    try:
        video_pt, audio_pt = parse_sdp(response)
    except EOFError as err:
        print(f"Stream inválido: {err}", file=sys.stderr)
        response.close()
        return 1

    if video_pt is None:
        print("El stream no anuncia vídeo H264", file=sys.stderr)
        response.close()
        return 1

    use_audio = audio_pt is not None and not args.no_audio
    ts_read, ts_write = os.pipe()
    print(f"live: {url} video_pt={video_pt} audio_pt={audio_pt} out={out_dir}", file=sys.stderr)
    try:
        proc = start_ffmpeg(out_dir, ts_read)
    except OSError as err:
        print(f"No se pudo iniciar ffmpeg: {err}", file=sys.stderr)
        os.close(ts_read)
        os.close(ts_write)
        response.close()
        return 1
    os.close(ts_read)

    started = time.monotonic()
    muxer = TSMuxer(ts_write, audio=use_audio)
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
    other_frames = 0
    bad_audio = 0
    last_report = started
    last_tables = started

    try:
        while not stopped:
            now = time.monotonic()
            if args.seconds and now - started >= args.seconds:
                break
            if proc.poll() is not None:
                print(f"ffmpeg terminó con código {proc.returncode}", file=sys.stderr)
                break
            header = read_exact(response, 8)
            if header[0] != 0x24:
                print(f"Trama inválida: 0x{header[0]:02x}", file=sys.stderr)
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
            elif use_audio and pt == audio_pt and payload:
                if is_adts(payload):
                    pts = int(clock.seconds(timestamp, now) * 90000)
                    muxer.write_audio(payload, pts)
                    audio_frames += 1
                else:
                    bad_audio += 1
            else:
                other_frames += 1
            now = time.monotonic()
            if now - last_tables >= 1:
                muxer.write_tables()
                last_tables = now
            if now - last_report >= 5:
                print(
                    f"stats video={video_frames} audio={audio_frames} "
                    f"otros={other_frames} audio_no_adts={bad_audio}",
                    file=sys.stderr,
                )
                last_report = now
    except (EOFError, BrokenPipeError, OSError) as err:
        if not stopped:
            print(f"Stream cortado: {err}", file=sys.stderr)
    finally:
        try:
            os.close(ts_write)
        except OSError:
            pass
        try:
            proc.wait(timeout=10)
        except subprocess.TimeoutExpired:
            proc.terminate()
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                proc.kill()
        response.close()

    print(
        f"listo: {os.path.join(out_dir, 'live.m3u8')} "
        f"video={video_frames} audio={audio_frames} otros={other_frames}",
        file=sys.stderr,
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
