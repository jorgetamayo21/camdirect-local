import os
import struct

TS_SIZE = 188
PID_PAT = 0x0000
PID_PMT = 0x1000
PID_VIDEO = 0x0100
PID_AUDIO = 0x0101


def crc32_mpeg(data):
    crc = 0xFFFFFFFF
    for byte in data:
        crc ^= byte << 24
        for _ in range(8):
            if crc & 0x80000000:
                crc = ((crc << 1) ^ 0x04C11DB7) & 0xFFFFFFFF
            else:
                crc = (crc << 1) & 0xFFFFFFFF
    return crc


def pts_bytes(pts):
    pts &= (1 << 33) - 1
    return bytes([
        0x21 | ((pts >> 29) & 0x0E),
        (pts >> 22) & 0xFF,
        0x01 | ((pts >> 14) & 0xFE),
        (pts >> 7) & 0xFF,
        0x01 | ((pts << 1) & 0xFE),
    ])


class TSMuxer:
    def __init__(self, fd, audio=True):
        self.fd = fd
        self.audio = audio
        self.cc = {}

    def write(self, data):
        view = memoryview(data)
        while view:
            written = os.write(self.fd, view)
            if written <= 0:
                raise BrokenPipeError("pipe cerrado")
            view = view[written:]

    def _packet(self, pid, payload, pusi):
        offset = 0
        first = True
        while offset < len(payload):
            chunk = payload[offset:offset + TS_SIZE - 4]
            offset += len(chunk)
            cc = self.cc.get(pid, 0)
            self.cc[pid] = (cc + 1) & 0x0F
            b1 = (0x40 if (pusi and first) else 0x00) | ((pid >> 8) & 0x1F)
            b2 = pid & 0xFF
            if len(chunk) == TS_SIZE - 4:
                b3 = 0x10 | cc
                packet = bytes((0x47, b1, b2, b3)) + chunk
            else:
                adapt_len = TS_SIZE - 5 - len(chunk)
                b3 = 0x30 | cc
                if adapt_len > 0:
                    adapt = bytes((adapt_len, 0x00)) + b"\xFF" * (adapt_len - 1)
                else:
                    adapt = b"\x00"
                packet = bytes((0x47, b1, b2, b3)) + adapt + chunk
            self.write(packet)
            first = False

    def _section(self, pid, section):
        self._packet(pid, b"\x00" + section, True)

    def write_tables(self):
        pat_body = struct.pack(">H", 1) + b"\xC1\x00\x00" + struct.pack(">H", 1) + struct.pack(">H", 0xE000 | PID_PMT)
        pat_head = b"\x00" + struct.pack(">H", 0xB000 | (len(pat_body) + 4))
        pat = pat_head + pat_body
        pat += struct.pack(">I", crc32_mpeg(pat))
        self._section(PID_PAT, pat)

        streams = bytes((0x1B,)) + struct.pack(">H", 0xE000 | PID_VIDEO) + b"\xF0\x00"
        if self.audio:
            streams += bytes((0x0F,)) + struct.pack(">H", 0xE000 | PID_AUDIO) + b"\xF0\x00"
        pmt_body = struct.pack(">H", 1) + b"\xC1\x00\x00" + struct.pack(">H", 0xE000 | PID_VIDEO) + b"\xF0\x00" + streams
        pmt_head = b"\x02" + struct.pack(">H", 0xB000 | (len(pmt_body) + 4))
        pmt = pmt_head + pmt_body
        pmt += struct.pack(">I", crc32_mpeg(pmt))
        self._section(PID_PMT, pmt)

    def _pes(self, pid, stream_id, payload, pts):
        header_len = 5
        pes_len = 3 + header_len + len(payload)
        if pes_len > 0xFFFF:
            pes_len = 0
        pes = b"\x00\x00\x01" + bytes((stream_id,)) + struct.pack(">H", pes_len)
        pes += b"\x80\x80" + bytes((header_len,)) + pts_bytes(pts)
        self._packet(pid, pes + payload, True)

    def write_video(self, payload, pts):
        self._pes(PID_VIDEO, 0xE0, payload, pts)

    def write_audio(self, payload, pts):
        self._pes(PID_AUDIO, 0xC0, payload, pts)
