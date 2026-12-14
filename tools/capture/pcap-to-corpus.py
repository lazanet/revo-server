#!/usr/bin/env python3
"""
Turn a packet capture into per-connection frame dumps, without Wireshark.

Every capture this project has used so far (PES 2013's, the PES5/PES6
sessions) was decoded by a one-off script written for that one file. This is
the general version: point it at any classic-format .pcap and a host/port
belonging to whichever side you want called "server", and it prints or
writes, in capture order, exactly which bytes crossed the wire in each
direction on each TCP connection.

It does not try to guess where one protocol message ends and the next
begins. TCP has no message boundaries of its own, and for a title whose
framing is genuinely unresolved (PES 2021, as of this writing) guessing
would silently launder that unresolved question into the shape of the
output. Every record here is exactly one TCP segment as captured, in
sequence order, so the framing decision stays visible in the data instead
of vanishing into a formatting choice.

Usage:

    python3 tools/capture/pcap-to-corpus.py capture.pcap \\
        --server-ip 203.0.113.104 --server-port 10000 \\
        --out corpus/pes2021/raw/eula-attempt.json

    python3 tools/capture/pcap-to-corpus.py capture.pcap --list

`--list` prints one line per TCP flow (endpoints, packet count, payload
bytes) and exits, the way the old ad hoc `pcap-flows.py` did for the PES
2013 capture - use it first to see what is even in the file before picking
a flow to dump in full.

Only stdlib. No pcap library, because this has to run on whatever machine
just did the capture, which may have nothing else installed.
"""

import argparse
import json
import struct
import sys

PCAP_MAGIC_LE = 0xA1B2C3D4
PCAP_MAGIC_LE_NS = 0xA1B23C4D
PCAP_MAGIC_BE = 0xD4C3B2A1
PCAP_MAGIC_BE_NS = 0x4D3CB2A1
PCAPNG_MAGIC = b"\x0a\x0d\x0d\x0a"

LINKTYPE_ETHERNET = 1
LINKTYPE_LINUX_SLL = 113  # what `tcpdump -i any` writes - no real link layer to parse


def read_global_header(data, path):
    if data[0:4] == PCAPNG_MAGIC:
        raise ValueError(
            f"{path}: this is pcapng, not classic pcap. Convert it first with "
            f"`tshark -F pcap -r {path} -w {path}.classic.pcap`, then point this "
            f"tool at the .classic.pcap file."
        )
    magic = struct.unpack("<I", data[0:4])[0]
    if magic in (PCAP_MAGIC_LE, PCAP_MAGIC_LE_NS):
        endian = "<"
    elif magic in (PCAP_MAGIC_BE, PCAP_MAGIC_BE_NS):
        endian = ">"
    else:
        raise ValueError(f"{path}: unrecognized magic {data[0:4].hex()}, not a pcap file")
    _, _, _, _, _, snaplen, linktype = struct.unpack(endian + "IHHiIII", data[0:24])
    return endian, snaplen, linktype


def iter_raw_packets(data, endian):
    off = 24
    while off + 16 <= len(data):
        ts_sec, ts_usec, incl_len, _orig_len = struct.unpack(
            endian + "IIII", data[off : off + 16]
        )
        off += 16
        if off + incl_len > len(data):
            break  # truncated capture, e.g. tcpdump killed mid-write
        yield ts_sec + ts_usec / 1e6, data[off : off + incl_len]
        off += incl_len


def strip_link_layer(pkt, linktype):
    """Return (ethertype, payload) with the link-layer header removed, or None
    for anything that is not IPv4 - this project has no titles that speak
    IPv6, and a STUN/UDP capture on the side is out of scope for this tool."""
    if linktype == LINKTYPE_ETHERNET:
        if len(pkt) < 14:
            return None
        ethertype = struct.unpack(">H", pkt[12:14])[0]
        payload = pkt[14:]
        if ethertype == 0x8100:  # one 802.1Q VLAN tag
            if len(payload) < 4:
                return None
            ethertype = struct.unpack(">H", payload[2:4])[0]
            payload = payload[4:]
        return ethertype, payload
    if linktype == LINKTYPE_LINUX_SLL:
        if len(pkt) < 16:
            return None
        ethertype = struct.unpack(">H", pkt[14:16])[0]
        return ethertype, pkt[16:]
    raise ValueError(
        f"unsupported linktype {linktype}; this tool only reads Ethernet (1) and "
        f"Linux cooked capture / SLL (113, what `tcpdump -i any` produces)"
    )


def parse_ipv4_tcp(payload):
    """Returns (src_ip, dst_ip, src_port, dst_port, tcp_flags, tcp_payload) or
    None if this is not IPv4-over-TCP."""
    if len(payload) < 20:
        return None
    ihl = (payload[0] & 0x0F) * 4
    if ihl < 20 or len(payload) < ihl:
        return None
    proto = payload[9]
    if proto != 6:  # TCP only - see strip_link_layer's note on scope
        return None
    total_len = struct.unpack(">H", payload[2:4])[0]
    ip_end = min(total_len, len(payload)) if total_len else len(payload)
    src_ip = ".".join(str(b) for b in payload[12:16])
    dst_ip = ".".join(str(b) for b in payload[16:20])
    tcp = payload[ihl:ip_end]
    if len(tcp) < 20:
        return None
    src_port, dst_port = struct.unpack(">HH", tcp[0:4])
    tcp_flags = tcp[13]
    data_off = (tcp[12] >> 4) * 4
    tcp_payload = tcp[data_off:]
    return src_ip, dst_ip, src_port, dst_port, tcp_flags, tcp_payload


def load_flows(pcap_path):
    """Returns an ordered dict: (src_ip, src_port, dst_ip, dst_port) -> list of
    (timestamp, tcp_flags, payload_bytes), keyed by the direction each segment
    actually travelled, in file order."""
    with open(pcap_path, "rb") as f:
        data = f.read()
    if len(data) >= 4 and data[0:4] == PCAPNG_MAGIC:
        # Check this before the length floor below: a truncated pcapng capture
        # is still identifiable from its first 4 bytes, and that specific
        # error is far more actionable than a generic "too short."
        read_global_header(data, pcap_path)
    if len(data) < 24:
        raise ValueError(f"{pcap_path}: too short to be a pcap file ({len(data)} bytes)")
    endian, _snaplen, linktype = read_global_header(data, pcap_path)
    flows = {}
    for ts, pkt in iter_raw_packets(data, endian):
        stripped = strip_link_layer(pkt, linktype)
        if stripped is None:
            continue
        ethertype, ip_payload = stripped
        if ethertype != 0x0800:  # IPv4 only
            continue
        parsed = parse_ipv4_tcp(ip_payload)
        if parsed is None:
            continue
        src_ip, dst_ip, src_port, dst_port, flags, tcp_payload = parsed
        key = (src_ip, src_port, dst_ip, dst_port)
        flows.setdefault(key, []).append((ts, flags, tcp_payload))
    return flows


def canonical_flow_key(key):
    """Two directions of the same connection get two dict entries above
    ((a,pa,b,pb) and (b,pb,a,pa)); merge them under one flow id for --list and
    for picking which flow --server-ip/--server-port refers to."""
    a_ip, a_port, b_ip, b_port = key
    return tuple(sorted([(a_ip, a_port), (b_ip, b_port)]))


def merge_bidirectional(flows):
    merged = {}
    order = []
    for key, segments in flows.items():
        ckey = canonical_flow_key(key)
        if ckey not in merged:
            merged[ckey] = []
            order.append(ckey)
        for ts, flags, payload in segments:
            src, dst = key[0:2], key[2:4]
            merged[ckey].append((ts, src, dst, flags, payload))
    for ckey in order:
        merged[ckey].sort(key=lambda rec: rec[0])
    return order, merged


def list_flows(pcap_path):
    flows = load_flows(pcap_path)
    order, merged = merge_bidirectional(flows)
    for ckey in order:
        recs = merged[ckey]
        total_bytes = sum(len(payload) for *_, payload in recs)
        payload_bytes = sum(len(payload) for *_, payload in recs if payload)
        (ip_a, port_a), (ip_b, port_b) = ckey
        print(
            f"{ip_a}:{port_a} <-> {ip_b}:{port_b}  "
            f"segments={len(recs)} payload={payload_bytes}B (incl. empty ACKs: {total_bytes - payload_bytes} zero-length)"
        )


def dump_flow(pcap_path, server_ip, server_port, include_empty, out_path):
    flows = load_flows(pcap_path)
    order, merged = merge_bidirectional(flows)
    target = None
    for ckey in order:
        (ip_a, port_a), (ip_b, port_b) = ckey
        if (ip_a == server_ip and port_a == server_port) or (
            ip_b == server_ip and port_b == server_port
        ):
            target = ckey
            break
    if target is None:
        raise ValueError(
            f"no flow in {pcap_path} touches {server_ip}:{server_port}. "
            f"Run with --list to see what connections are actually in the capture."
        )
    records = []
    for ts, src, dst, flags, payload in merged[target]:
        if not payload and not include_empty:
            continue
        direction = "c2s" if (dst[0] == server_ip and dst[1] == server_port) else "s2c"
        records.append(
            {
                "t": round(ts, 6),
                "direction": direction,
                "src": f"{src[0]}:{src[1]}",
                "dst": f"{dst[0]}:{dst[1]}",
                "flags": flags,
                "len": len(payload),
                "hex": payload.hex(),
            }
        )
    doc = {
        "source_pcap": pcap_path,
        "server": f"{server_ip}:{server_port}",
        "segments": records,
    }
    text = json.dumps(doc, indent=2)
    if out_path:
        with open(out_path, "w") as f:
            f.write(text + "\n")
        print(f"wrote {len(records)} segments to {out_path}", file=sys.stderr)
    else:
        print(text)


def main():
    parser = argparse.ArgumentParser(
        description="Dump the TCP payload bytes of one flow from a pcap, in order.",
        formatter_class=argparse.RawDescriptionHelpFormatter,
        epilog=__doc__,
    )
    parser.add_argument("pcap", help="path to a classic-format .pcap file")
    parser.add_argument("--list", action="store_true", help="list flows and exit")
    parser.add_argument("--server-ip", help="the endpoint to call \"server\" in the dump")
    parser.add_argument(
        "--server-port", type=int, help="the port on --server-ip to call \"server\""
    )
    parser.add_argument(
        "--include-empty",
        action="store_true",
        help="keep zero-payload segments (pure ACKs, SYN/FIN) - useful for timing, "
        "noise for reading the protocol",
    )
    parser.add_argument("--out", help="write JSON here instead of stdout")
    args = parser.parse_args()

    if args.list:
        list_flows(args.pcap)
        return
    if not args.server_ip or args.server_port is None:
        parser.error("--server-ip and --server-port are required unless --list is given")
    dump_flow(args.pcap, args.server_ip, args.server_port, args.include_empty, args.out)


if __name__ == "__main__":
    main()
