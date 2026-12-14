#!/usr/bin/env python3
"""Record what the server answers the twenty-two group requests with.

Run against a recorded session and commit the output to
`corpus/seam/captured-fb-groups.json`.

A server with no group surface gives every one of these its default answer.
That is still the only independent check on the inferred reply ids available
without a client: where the inferred answer is request + 1 the two agree, and
where it is not the divergence is deliberate and recorded.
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


ID = struct.pack("!i", 7)
NAME = b"Playmakers\0"

# Request bodies as inferred.
CASES = {
    "group_search": (0x5020, bytes([1]) + NAME),
    "group_info": (0x5024, ID),
    "group_apply": (0x5030, ID),
    "group_apply_cancel": (0x5032, b""),
    "group_applicant_decide": (0x5036, ID + bytes([1])),
    "group_applicants": (0x503A, b""),
    "group_invite": (0x5040, ID),
    "group_invite_respond": (0x5043, bytes([1])),
    "group_invite_cancel": (0x5047, b""),
    "group_kick": (0x5050, ID + b"no reason\0"),
    "group_members": (0x5060, b""),
    "group_matches": (0x5070, ID),
    "group_message": (0x5084, ID + b"hello\0"),
    "group_bans": (0x508E, b""),
    "group_leader_offer": (0x50A0, ID),
    "group_leader_respond": (0x50A3, bytes([1])),
    "group_leave": (0x50B0, b"leaving\0"),
    "group_disband": (0x50C0, b""),
    "group_permission_toggle": (0x50D0, ID),
    "group_recruiting_set": (0x50E0, bytes([1]) + b"join us\0"),
    "group_create": (0x50F0, NAME),
    "group_comment_set": (0x50F2, b"hello\0"),
}


def main() -> int:
    port = int(sys.argv[1]) if len(sys.argv) > 1 else 20200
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
