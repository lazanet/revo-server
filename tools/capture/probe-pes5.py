#!/usr/bin/env python3
"""Record what a PES5 server answers this dialect's own requests with.

Run against a PES5/PES6 server started for PES5 and commit the output to `corpus/seam/captured-fb-pes5.json`.

The requests here are the ones PES6 does not have or reads differently: the
challenge flow, the ready toggle, team selection and the match packets. Their
reply ids are what this settles; the record layouts inside them need a session,
which an unauthenticated probe does not have.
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


ROOM = struct.pack("!i", 1)

CASES = {
    # The challenge flow. A room id and a ping byte twenty bytes in.
    "challenge": (0x4320, ROOM + bytes(16) + bytes([0x63]) + bytes(3)),
    "challenge_respond": (0x4323, bytes([1])),
    "challenge_cancel": (0x4325, b""),
    # Colliding ids, sent as this dialect reads them.
    "ready_toggle": (0x4360, bytes([1])),
    "team_select": (0x4366, struct.pack("!H", 11)),
    "favourite_team": (0x4110, struct.pack("!H", 11)),
    "favourite_player": (0x4114, struct.pack("!i", 7)),
    # Match packets PES6 puts elsewhere.
    "match_time": (0x4364, bytes([6])),
    "goal_scored": (0x4368, bytes([0])),
    "match_exit": (0x4370, bytes([0, 0])),
    # Shared, for comparison against the PES6 capture.
    "room_list": (0x4300, b""),
    "heartbeat": (0x0005, b"\x01\x02\x03\x04"),
}


def main() -> int:
    port = int(sys.argv[1]) if len(sys.argv) > 1 else 20100
    result = {}
    for name, (packet_id, body) in CASES.items():
        with socket.create_connection(("127.0.0.1", port), timeout=3) as sock:
            sock.sendall(encode(packet_id, 1, body))
            time.sleep(0.25)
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
