#!/usr/bin/env python3
"""Record what the server answers the friends and inbox requests with.

Run against a recorded session and commit the output to
`corpus/seam/captured-fb-social.json`.

Only `0x4580` and `0x4780` may have real answers; the six mutations get the
default answer. That is still worth capturing, because the default answer is
what establishes each reply id and body width: the inferred reply ids agree on
five and differ on `0x4510`, inferred at request + 2.

Probed from an unauthenticated connection. None of these handlers looks at
session state, which is itself the finding that makes the capture reproducible.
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


TARGET = struct.pack("!i", 7)

CASES = {
    "friend_list": (0x4580, b""),
    "friend_add": (0x4504, TARGET),
    "friend_respond": (0x4508, bytes([1])),
    "friend_cancel": (0x450B, b""),
    "friend_remove": (0x4510, TARGET),
    "player_block": (0x4520, TARGET),
    "player_unblock": (0x4522, TARGET),
    "inbox": (0x4780, b""),
}


def main() -> int:
    port = int(sys.argv[1]) if len(sys.argv) > 1 else 20200
    result = {}
    for name, (packet_id, body) in CASES.items():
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
