#!/usr/bin/env python3
import argparse
import os
import signal
import socket
import subprocess
import sys
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
WEB_DIR = os.path.join(ROOT, "web")


class Handler(SimpleHTTPRequestHandler):
    extensions_map = {
        **SimpleHTTPRequestHandler.extensions_map,
        ".m3u8": "application/vnd.apple.mpegurl",
        ".ts": "video/mp2t",
        ".js": "text/javascript",
        ".html": "text/html",
        ".css": "text/css",
    }

    def __init__(self, *args, hls_dir=None, **kwargs):
        self.hls_dir = hls_dir
        super().__init__(*args, directory=WEB_DIR, **kwargs)

    def translate_path(self, path):
        path = path.split("?", 1)[0].split("#", 1)[0]
        if path in ("", "/", "/index.html"):
            return os.path.join(WEB_DIR, "index.html")
        if path.startswith("/vendor/"):
            return self.safe_join(WEB_DIR, path[len("/"):])
        if path.startswith("/hls/"):
            return self.safe_join(self.hls_dir, path[len("/hls/"):])
        return super().translate_path(path)

    @staticmethod
    def safe_join(base, relative):
        base = os.path.abspath(base)
        target = os.path.abspath(os.path.join(base, relative))
        if target != base and not target.startswith(base + os.sep):
            return os.path.join(base, "index.html")
        return target

    def end_headers(self):
        if self.path.split("?", 1)[0].endswith(".m3u8"):
            self.send_header("Cache-Control", "no-store")
        self.send_header("Access-Control-Allow-Origin", "*")
        super().end_headers()

    def log_message(self, fmt, *args):
        sys.stderr.write("%s - %s\n" % (self.address_string(), fmt % args))


def lan_ip(target):
    sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    try:
        sock.connect((target, 80))
        return sock.getsockname()[0]
    except OSError:
        try:
            return socket.gethostbyname(socket.gethostname())
        except OSError:
            return "127.0.0.1"
    finally:
        sock.close()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--port", type=int, default=8090)
    parser.add_argument("--bind", default="0.0.0.0")
    parser.add_argument("--stream", default="12")
    parser.add_argument("--hls-dir", default=os.path.expanduser("~/.local/share/wifi_cam/hls"))
    parser.add_argument("--no-audio", action="store_true")
    parser.add_argument("--no-demux", action="store_true")
    args = parser.parse_args()

    hls_dir = os.path.abspath(args.hls_dir)
    os.makedirs(hls_dir, mode=0o700, exist_ok=True)
    os.chmod(hls_dir, 0o700)

    demux = None
    if not args.no_demux:
        cmd = [
            sys.executable,
            os.path.join(HERE, "live_demux.py"),
            "--stream", args.stream,
            "--out", hls_dir,
        ]
        if args.no_audio:
            cmd.append("--no-audio")
        demux = subprocess.Popen(cmd)

    handler = partial(Handler, hls_dir=hls_dir)
    server = ThreadingHTTPServer((args.bind, args.port), handler)
    server.daemon_threads = True
    ip = lan_ip(os.environ.get("CAM_IP", "192.0.2.10"))
    print(f"URL: http://{ip}:{args.port}/", file=sys.stderr, flush=True)
    print("Ctrl-C para detener", file=sys.stderr, flush=True)

    def stop(_signum, _frame):
        raise KeyboardInterrupt

    signal.signal(signal.SIGTERM, stop)

    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass
    finally:
        server.server_close()
        if demux is not None:
            demux.terminate()
            try:
                demux.wait(timeout=8)
            except subprocess.TimeoutExpired:
                demux.kill()
                demux.wait()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
