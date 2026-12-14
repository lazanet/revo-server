#!/usr/bin/env python3
"""Record what the server answers the quick match and search requests with.

Run against a recorded session and commit the output to
`corpus/seam/captured-fb-quick-match.json`. It exists because reading the source
was not enough: `0x6021` comes back with a zero-length body while `0x6024` and
`0x6031`, which reach the same server's default handler, come back with four,
and an earlier version of our renderer picked the wrong width for all three on
reasoning alone.

Everything here is probed from an unauthenticated connection, which is what the
server answers these on: none of the five handlers looks at session state.
"""
import hashlib
import json
import socket
import struct
import sys
import time

XOR = bytes.fromhex("a677957c")


def obfuscate(b: bytes, offset: int = 0) -> bytes:
    return bytes(c ^ XOR[(i + offset) % 4] for i, c in enumerate(b))


def encode(packet_id: int, count: int, body: bytes = b"") -> bytes:
    header = struct.pack("!HHI", packet_id, len(body), count)
    return obfuscate(header + hashlib.md5(header + body).digest() + body)


def decode_all(buf: bytes):
    out, at = [], 0
    while at + 24 <= len(buf):
        header = obfuscate(buf[at : at + 8])
        packet_id, body_len, _count = struct.unpack("!HHI", header)
        if at + 24 + body_len > len(buf):
            break
        rest = obfuscate(buf[at + 8 : at + 24 + body_len], 8)
        out.append((packet_id, rest[16:]))
        at += 24 + body_len
    return out


# name -> (request id, request body). Bodies inferred.
CASES = {
    "quick_match_search": (0x6020, bytes([10, 1, 0])),
    "quick_match_cancel": (0x6023, b""),
    "quick_match_result": (0x6030, b""),
    "player_search": (0x4600, bytes([1]) + b"tester".ljust(16, b"\0")),
    "quick_match_legacy": (0x4A00, b""),
}


def main() -> int:
    port = int(sys.argv[1]) if len(sys.argv) > 1 else 20200
    result = {}
    for name, (packet_id, body) in CASES.items():
        # One connection per case, so a reply cannot be attributed to the wrong
        # request by arriving late.
        with socket.create_connection(("127.0.0.1", port), timeout=3) as sock:
            sock.sendall(encode(packet_id, 1, body))
            time.sleep(0.3)
            sock.settimeout(0.5)
            try:
                data = sock.recv(65536)
            except socket.timeout:
                data = b""
        result[name] = {
            "port": port,
            "request": packet_id,
            "request_body": body.hex(),
            "packets": [{"id": i, "body": b.hex()} for i, b in decode_all(data)],
        }
    json.dump(result, sys.stdout, indent=1)
    print()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
