import argparse
import json
import os
import struct
import subprocess
import sys


def load_frames(frames_dir):
    meta_path = os.path.join(frames_dir, "frames.jsonl")
    bin_path = os.path.join(frames_dir, "frames.bin")
    if not os.path.exists(meta_path) or not os.path.exists(bin_path):
        raise SystemExit(f"Faltan {meta_path} o {bin_path}")

    meta = {}
    with open(meta_path, "r", encoding="utf-8") as fh:
        for line in fh:
            line = line.strip()
            if not line:
                continue
            item = json.loads(line)
            meta[item["seq"]] = item

    frames = []
    with open(bin_path, "rb") as fh:
        while True:
            header = fh.read(10)
            if len(header) < 10:
                break
            length = struct.unpack(">I", header[:4])[0]
            direction = "recv" if header[4] == 0 else "sent"
            is_binary = bool(header[5])
            seq = struct.unpack(">I", header[6:10])[0]
            payload = fh.read(length)
            if len(payload) < length:
                break
            frames.append((seq, direction, is_binary, payload))
    return meta, frames


def find_first_start_code(payload):
    candidates = []
    for marker, size in ((b"\x00\x00\x00\x01", 4), (b"\x00\x00\x01", 3)):
        pos = payload.find(marker)
        if pos >= 0:
            candidates.append((pos, size))
    return min(candidates) if candidates else (None, None)


def extract_h264(frames_dir):
    meta, frames = load_frames(frames_dir)
    out = bytearray()
    used = 0
    skipped = 0

    for seq, direction, is_binary, payload in frames:
        item = meta.get(seq, {})
        if direction != "recv" or not is_binary:
            continue
        if "kp2p.dvr163.com" not in item.get("host", ""):
            continue
        if not payload.startswith(b"\xab\xbc\xcd\xde"):
            continue

        h264 = payload.find(b"H264")
        if h264 < 0:
            skipped += 1
            continue
        tail = payload[h264 + 4:]
        pos, size = find_first_start_code(tail)
        if pos is None:
            skipped += 1
            continue

        out += payload[h264 + 4 + pos:]
        used += 1

    return out, used, skipped


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("frames_dir")
    parser.add_argument("out")
    parser.add_argument("--fps", type=int, default=25)
    args = parser.parse_args()

    data, used, skipped = extract_h264(args.frames_dir)
    if not data:
        print("No se encontraron frames H264 en la captura.", file=sys.stderr)
        return 1
    if used == 0:
        print("No se pudo extraer vídeo.", file=sys.stderr)
        return 1

    h264_path = os.path.join(args.frames_dir, "playback.h264")
    fd = os.open(h264_path, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    with os.fdopen(fd, "wb") as fh:
        fh.write(data)
    os.chmod(h264_path, 0o600)

    out_path = os.path.abspath(args.out)
    os.makedirs(os.path.dirname(out_path), exist_ok=True)
    cmd = [
        "ffmpeg", "-v", "error", "-fflags", "+genpts", "-r", str(args.fps),
        "-i", h264_path, "-c", "copy", "-y", out_path,
    ]
    result = subprocess.run(cmd, capture_output=True, text=True)
    if result.returncode != 0:
        err = (result.stderr or "").strip()
        print("ffmpeg falló:", err[:500], file=sys.stderr)
        return 1
    os.chmod(out_path, 0o600)

    probe = [
        "ffprobe", "-v", "error",
        "-show_entries", "stream=codec_name,width,height,avg_frame_rate",
        "-show_entries", "format=duration",
        "-of", "default=noprint_wrappers=1", out_path,
    ]
    info = subprocess.run(probe, capture_output=True, text=True)
    print(info.stdout.strip())
    print(f"frames={used} skipped={skipped} h264_bytes={len(data)} out={out_path}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
