#!/usr/bin/env python3
"""List the TLS record types on each port-443 connection in a capture.

Written for one question: did the PES 2013 client in `corpus/pes2013/pes2013.pcap`
ever send an HTTP request over TLS to `GateInfo.php`? It did not, and that is what
settles whether its binary gate port is a client constant or something the gate
told it. See `corpus/pes2013/README.md`.

Record contents after ChangeCipherSpec are encrypted, so the handshake-message
and alert codes printed past that point are ciphertext and mean nothing. The
useful signal is which record types appear at all: a connection that carries no
ApplicationData carried no request.
"""
import struct
import sys

RECORD_TYPES = {20: "ChangeCipherSpec", 21: "Alert", 22: "Handshake", 23: "ApplicationData"}
HANDSHAKE_TYPES = {
    1: "ClientHello",
    2: "ServerHello",
    11: "Certificate",
    12: "ServerKeyExchange",
    14: "ServerHelloDone",
    16: "ClientKeyExchange",
    20: "Finished",
}


def tcp_streams(path, port):
    """Reassemble payload per (client port, direction) for connections on `port`."""
    data = open(path, "rb").read()
    at = 24  # skip the pcap file header
    streams = {}
    while at + 16 <= len(data):
        _ts, _us, incl, _orig = struct.unpack("<IIII", data[at : at + 16])
        packet = data[at + 16 : at + 16 + incl]
        at += 16 + incl
        if len(packet) < 34 or packet[12:14] != b"\x08\x00":
            continue
        ip = packet[14:]
        header_len = (ip[0] & 0xF) * 4
        if ip[9] != 6:
            continue
        tcp = ip[header_len:]
        src_port, dst_port = struct.unpack("!HH", tcp[:4])
        data_offset = (tcp[12] >> 4) * 4
        total = struct.unpack("!H", ip[2:4])[0]
        payload = tcp[data_offset:][: total - header_len - data_offset]
        if port not in (src_port, dst_port) or not payload:
            continue
        conn = src_port if dst_port == port else dst_port
        direction = "client -> server" if dst_port == port else "server -> client"
        streams.setdefault((conn, direction), bytearray()).extend(payload)
    return streams


def records(stream):
    at = 0
    while at + 5 <= len(stream):
        kind = stream[at]
        length = struct.unpack("!H", stream[at + 3 : at + 5])[0]
        body = stream[at + 5 : at + 5 + length]
        yield kind, body, length
        at += 5 + length


def main():
    path = sys.argv[1] if len(sys.argv) > 1 else "corpus/pes2013/pes2013.pcap"
    port = int(sys.argv[2]) if len(sys.argv) > 2 else 443
    for (conn, direction), stream in sorted(tcp_streams(path, port).items()):
        print(f"--- client port {conn}, {direction}, {len(stream)} bytes ---")
        seen_app_data = False
        for kind, body, length in records(stream):
            name = RECORD_TYPES.get(kind, f"type {kind}")
            detail = ""
            if kind == 22 and body:
                detail = " " + HANDSHAKE_TYPES.get(body[0], f"encrypted or type {body[0]}")
            if kind == 23:
                seen_app_data = True
            print(f"    {name}{detail}, {length} bytes")
        print(f"    => application data: {'yes' if seen_app_data else 'NONE'}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
