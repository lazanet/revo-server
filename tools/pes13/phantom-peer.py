#!/usr/bin/env python3
"""The phantom player's end of PES 2013's peer-to-peer protocol, for tracing.

The server can plant a phantom in a room (PES13_PHANTOM); the client then
sends that address STUN-framed messages carrying NTL's own attributes (see
corpus/pes2013/reference/ntl-p2p-attributes.txt). This listens there, records
every datagram in both directions to a jsonl, and answers what it knows how
to answer, so each step of the handshake can be driven one at a time.

What it does, from a reading of the client's NTL code (addresses in
corpus/pes2013/reference/ntl-p2p-attributes.txt):

- Every request (0x0001 Binding, 0x080a UHP_FINALIZE, anything else) gets its
  success response, method | 0x100, on the same transaction id, carrying this
  side's RP_P2P_HEADER. A Binding success also carries XOR-MAPPED-ADDRESS
  (RFC 5389); the client ignores it. UHP_FINALIZE's success carries
  UHP_FINALIZE_RET = 0x40000, the value the client itself sends for "done".
- Once the client has been heard from, the phantom sends its own Binding
  Request and repeats it until answered. The client marks a peer connected
  only when both directions have completed, and it accepts a peer's request
  only if the header's SIGN is that peer's pid as decimal text.

Then the game's own peer layer ("Multiplayer", docs/pes2013-match-setup.md
and corpus/pes2013/reference/multiplayer-protocol.txt), raw UDP on the same
socket, anything that is not STUN. The client is the session's host and only
answers joins, so once the NTL link is finalized the phantom sends a join
(type 6) until the host replies (type 7) with its slot, ACKs every reliable
host packet (flag 0x400), and sends a type 0 control packet every 1.5 s so
the host's 10 s watchdog keeps its slot.

The NTL header is TO u16, FROM u16, SEQ u32 (0), SIGN 16 bytes, all big-endian.
TO 0x0200 FROM 0x0001 mirrors the client's own requests (its reflexive
address, sent directly); SIGN is this phantom's pid.

    phantom-peer.py 5740 capture/phantom.jsonl [pid]
"""
import json, os, socket, struct, sys, time, zlib

COOKIE = 0x2112A442
NAMES = {0x0001: "MAPPED_ADDRESS", 0x0006: "USERNAME", 0x0008: "MESSAGE_INTEGRITY",
         0x0009: "ERROR_CODE", 0x0020: "XOR_MAPPED_ADDRESS", 0x8022: "SOFTWARE",
         0x8028: "FINGERPRINT", 0x9090: "RP_P2P_HEADER", 0x9091: "RP_RELIABILITY",
         0x9092: "RP_AMF_DATA", 0x9093: "RP_JSON_DATA", 0x9094: "RP_HOST_ADDRESS",
         0x9095: "RP_REFLEXIVE_ADDRESS", 0x9096: "RP_RELAYED_ADDRESS",
         0x9097: "RP_NAT_TYPE", 0x9098: "RP_SYNC_POINT", 0x9099: "RP_ENTRY_IDX",
         0x909a: "RP_PEER_STATUS", 0x909b: "RP_RAND_SEED",
         0x909c: "RP_RELIABILITY_ECHO", 0x909d: "UHP_FINALIZE_RET", 0x9999: "TERM"}


def parse(data):
    if len(data) < 20 or data[0] & 0xC0 or struct.unpack(">I", data[4:8])[0] != COOKIE:
        return None
    mtype, length = struct.unpack(">HH", data[:4])
    attrs, i = [], 20
    while i + 4 <= 20 + length and i + 4 <= len(data):
        at, al = struct.unpack(">HH", data[i:i + 4])
        attrs.append((at, data[i + 4:i + 4 + al]))
        i += 4 + al + (-al % 4)
    return mtype, data[8:20], attrs


def attr(at, value):
    return struct.pack(">HH", at, len(value)) + value + b"\0" * (-len(value) % 4)


def xor_mapped(host, port):
    ip = struct.unpack(">I", socket.inet_aton(host))[0]
    return attr(0x0020, struct.pack(">BBHI", 0, 1, port ^ (COOKIE >> 16), ip ^ COOKIE))


def message(mtype, txn, attrs):
    body = b"".join(attrs)
    return struct.pack(">HHI", mtype, len(body), COOKIE) + txn + body


def describe(parsed):
    mtype, txn, attrs = parsed
    return f"{mtype:#06x} txn={txn.hex()} " + " ".join(
        f"{NAMES.get(a, hex(a))}[{len(v)}]={v.hex()}" for a, v in attrs)


def _crc8_table():
    table = []
    for i in range(256):
        c = i
        for _ in range(8):
            c = ((c << 1) ^ 0x07) & 0xFF if c & 0x80 else (c << 1) & 0xFF
        table.append(c)
    return table


CRC8 = _crc8_table()   # poly 0x07, init 0; the client's table at 0x168e9d8 is this one


def mp_packet(payload, flags, src, dst, seq, pid, channel=0):
    """A Multiplayer packet: u16 BE length-2, u16 LE flags, CRC-8, src slot,
    dst slot, channel, u32 BE seq, u32 LE pid, then the payload XOR 0xd4.
    A packet that is neither control (0x80) nor an ACK is handed to the
    handler registered for its channel (0x10d9850)."""
    body = bytes(b ^ 0xD4 for b in payload)
    pkt = bytearray(struct.pack(">HHBBBBII", len(body) + 14, 0, 0, src, dst, channel, seq, 0) + body)
    struct.pack_into("<H", pkt, 2, flags)
    struct.pack_into("<I", pkt, 12, pid)
    c = 0
    for b in pkt:
        c = CRC8[c ^ b]
    pkt[4] = c
    return bytes(pkt)


# The byte scrambler behind flag 0x200 (0x12acee0): 64 key bytes at 0x14fa8d8
# in the client, applied as (b ^ K[a]) + K[c] over a walk of index pairs.
SCRAMBLE_KEY = bytes.fromhex(
    "067407b2a5bd14f32aad760be6ab4e8cad76d7d0cb8de7b7494274da07f9109b"
    "140a249361406ef0892147b0f31a3737c6a5d49a58e7bd0c2704a8fb7024c168")


def _scramble_pairs(n):
    u1, k = 0, 1
    for _ in range(n):
        if k == 0:
            k, u1 = 2, u1 + 1
        if u1 > 0x3F:
            u1 -= 0x40
        k -= 1
        u2 = u1 + 1
        if k == 0:
            k, u2 = 2, u1 + 2
        if u2 > 0x3F:
            u2 -= 0x40
        yield u1, u2
        k -= 1
        u1 = u2 + 1


def unscramble(data):
    return bytes(((b - SCRAMBLE_KEY[c]) & 0xFF) ^ SCRAMBLE_KEY[a]
                 for b, (a, c) in zip(data, _scramble_pairs(len(data))))


def mp_parse(data):
    if len(data) < 16 or struct.unpack_from(">H", data, 0)[0] + 2 != len(data):
        return None
    flags = struct.unpack_from("<H", data, 2)[0]
    payload = data[16:] if flags & 0x4000 else bytes(b ^ 0xD4 for b in data[16:])
    if not flags & 0x4000:
        if flags & 0x200:
            payload = unscramble(payload)
        if flags & 0x100:
            try:
                payload = zlib.decompress(payload)
            except zlib.error:
                pass
    return {"flags": flags, "src": data[5], "dst": data[6], "channel": data[7],
            "seq": struct.unpack_from(">I", data, 8)[0],
            "pid": struct.unpack_from("<I", data, 12)[0], "payload": payload,
            # 0x200 scrambled and 0x100 deflated payloads are logged as they are.
            "type": struct.unpack_from(">H", payload, 0)[0]
            if flags & 0x80 and len(payload) >= 2 else None}


def mp_join(pid, name):
    """Type 6, 0xb8 bytes: type, +4 0x10003000, +0xc requested slot (0 = any),
    +0x10 name, +0x80 pid LE (must equal the header's)."""
    p = bytearray(0xB8)
    struct.pack_into(">HHI", p, 0, 6, 0x1662, 0x10003000)
    enc = name.encode()[:47]
    p[0x10:0x10 + len(enc)] = enc
    struct.pack_into("<I", p, 0x80, pid)
    return bytes(p)


def usable_team_ids():
    path = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..",
                        "corpus", "pes2013", "reference", "useable-team-ids.txt")
    with open(path) as fh:
        return [int(l) for l in fh if l.strip() and not l.startswith("#")][:400]


def data_sync_messages(slot):
    """Channel 0x52: type 1 (total 0x330: 12-byte header, 400 u16, a flag byte
    at +0x32c) and the 0x124c blob as type 0 chunks (total 0x314: header,
    u32 LE offset, u32 LE length, up to 0x300 bytes) at 0, 0x300 .. 0x1200.
    Header: u16 BE type, u16 0, u32 BE total, u16 BE side (1 = AWAY), u8 slot."""
    one = bytearray(0x330)
    struct.pack_into(">HHIHB", one, 0, 1, 0, 0x330, 1, slot)
    # The 400 u16 are this player's usable team ids, big-endian, padded with
    # 0xffff: the host checks each side's team against them at kickoff
    # (0x586080), and a list of zeros names only team 0.
    ids = usable_team_ids()
    for i in range(400):
        struct.pack_into(">H", one, 0xC + 2 * i, ids[i] if i < len(ids) else 0xFFFF)
    out = [bytes(one)]
    for off in range(0, 0x124C, 0x300):
        n = min(0x300, 0x124C - off)
        chunk = bytearray(0x314)   # every chunk declares 0x314; the last is padded
        struct.pack_into(">HHIHB", chunk, 0, 0, 0, 0x314, 1, slot)
        struct.pack_into("<II", chunk, 0xC, off, n)
        out.append(bytes(chunk))
    return out


def header(pid):
    sign = str(pid).encode().ljust(16, b"\0")
    return attr(0x9090, struct.pack(">HHI", 0x0200, 0x0001, 0) + sign)


def main():
    port, out = int(sys.argv[1]), sys.argv[2]
    pid = int(sys.argv[3]) if len(sys.argv) > 3 else 900
    sock = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    sock.bind(("0.0.0.0", port))
    sock.settimeout(0.1)
    print(f"phantom peer {pid} on udp {port}, recording to {out}", flush=True)
    client, own_txn, answered, next_send, sends = None, None, False, 0.0, 0
    # Multiplayer: joining (finalized but no slot yet), then joined.
    mp = {"joining": False, "slot": None, "host": 1, "sends": 0, "next": 0.0, "alive": 0.0,
          "synced": False, "sync_next": 0.0, "data_done": False, "data_next": 0.0}
    with open(out, "a") as fh:
        def log(direction, peer, data):
            fh.write(json.dumps({"t": time.time(), "dir": direction, "peer": f"{peer[0]}:{peer[1]}",
                                 "len": len(data), "hex": data.hex()}) + "\n")
            fh.flush()
            p = parse(data)
            print(f"{time.strftime('%H:%M:%S')} {direction} {peer[0]}:{peer[1]} "
                  f"{describe(p) if p else data[:32].hex()}", flush=True)

        def send(peer, data):
            sock.sendto(data, peer)
            log("out", peer, data)

        while True:
            # Our own Binding Request, on the client's retransmit schedule
            # until a success response names its transaction.
            if client and not answered and time.time() >= next_send and sends < 8:
                if own_txn is None:
                    own_txn = os.urandom(12)
                send(client, message(0x0001, own_txn, [header(pid)]))
                sends += 1
                next_send = time.time() + [0.5, 1, 1.5, 2, 2.5, 3, 3, 3][sends - 1]
            now = time.time()
            if client and mp["joining"] and mp["slot"] is None and now >= mp["next"] and mp["sends"] < 10:
                send(client, mp_packet(mp_join(pid, "Phantom"), 0x0080, 0, 0xFF, 0, pid))
                mp["sends"] += 1
                mp["next"] = now + 0.2
            # The match setup's side sync (0x64f690): the host waits until
            # every peer has sent steps 0, 1 and 2 on channel 0x0f, each a u32
            # BE (code << 16) | value. Step 0 is the side, 1 = AWAY; 1 and 2
            # are sent as 0. Idempotent, so repeated until the host's own
            # third broadcast (mask 0x0042) shows it has moved on.
            if client and mp["slot"] is not None and not mp["synced"] and now >= mp["sync_next"]:
                for word in (0x00110001, 0x00210000, 0x00410000):
                    send(client, mp_packet(struct.pack(">I", word), 0x0000, mp["slot"], mp["host"],
                                           0, pid, channel=0x0F))
                mp["sync_next"] = now + 0.5
            # ONLINE DATA SYNC (channel 0x52): the host waits for each peer's
            # 800-byte type 1 blob (its usable team ids) and, in some modes, a
            # 0x124c-byte blob in type 0 chunks (CHOSEN zeros: that content is
            # not established). Resent until the host broadcasts its own
            # (type 1 or 3) on the channel.
            if client and mp["synced"] and not mp["data_done"] and now >= mp["data_next"]:
                for msg in data_sync_messages(mp["slot"]):
                    send(client, mp_packet(msg, 0x0000, mp["slot"], mp["host"], 0, pid, channel=0x52))
                mp["data_next"] = now + 2.0
            if client and mp["slot"] is not None and now >= mp["alive"]:
                send(client, mp_packet(b"\0\0", 0x0080, mp["slot"], mp["host"], 0, pid))
                mp["alive"] = now + 1.5
            try:
                data, peer = sock.recvfrom(65535)
            except socket.timeout:
                continue
            log("in", peer, data)
            p = parse(data)
            if not p:
                m = mp_parse(data)
                if m is None:
                    continue
                print(f"  mp flags={m['flags']:#06x} {m['src']}->{m['dst']} seq={m['seq']} "
                      f"pid={m['pid']} type={m['type']} payload={m['payload'][:24].hex()}", flush=True)
                if m["flags"] & 0x400 and not m["flags"] & 0x1000 and mp["slot"] is not None:
                    send(peer, mp_packet(bytes(16), 0x1080, mp["slot"], m["src"], m["seq"], pid))
                pl = m["payload"]
                # The host's RTT ping (control type 3, handler 0x10d0c90):
                # answered with the same payload and byte +3 set to 1.
                if m["type"] == 3 and len(pl) >= 4 and pl[3] == 0 and mp["slot"] is not None:
                    reply = bytearray(pl)
                    reply[3] = 1
                    send(peer, mp_packet(bytes(reply), 0x0080, mp["slot"], m["src"], 0, pid))
                # A ready barrier (control type 0x13, 0x10cf250): the host
                # asks with arg 0xffffffff; the answer is the same mask for
                # this slot.
                if m["type"] == 0x13 and len(pl) >= 16 and pl[12:16] == b"\xff" * 4 and mp["slot"] is not None:
                    ans = bytearray(pl[:16])
                    ans[4] = mp["slot"]
                    send(peer, mp_packet(bytes(ans), 0x0080, mp["slot"], m["src"], 0, pid))
                if m["channel"] == 0x52 and not m["flags"] & 0x1080 and len(pl) >= 2:
                    kind = struct.unpack_from(">H", pl, 0)[0]
                    print(f"  data sync from host: type {kind} len {len(pl)}", flush=True)
                    if kind in (1, 3):
                        mp["data_done"] = True
                if m["channel"] == 0x0F and not m["flags"] & 0x1080 and len(pl) >= 4:
                    code = struct.unpack_from(">I", pl, 0)[0] >> 16
                    print(f"  setup sync from host: code {code:#06x}", flush=True)
                    if code == 0x0042:
                        mp["synced"] = True
                if m["type"] == 7 and len(m["payload"]) >= 5:
                    result = struct.unpack_from(">H", m["payload"], 2)[0]
                    print(f"  join answered: result={result} slot={m['payload'][4]}", flush=True)
                    if result == 0:
                        mp["slot"], mp["host"], mp["alive"] = m["payload"][4], m["src"], 0.0
                continue
            mtype, txn, attrs = p
            if mtype & 0x0110 == 0:
                # A Connect carries the header and no RP_RELIABILITY; a
                # keepalive carries both. Each Connect is a new session on the
                # client's side (a new room), so this side's request starts
                # over even when the address is the same as last time.
                kinds = {a for a, _ in attrs}
                if mtype == 0x0001 and 0x9090 in kinds and 0x9091 not in kinds:
                    client, own_txn, answered, next_send, sends = peer, None, False, 0.0, 0
                    mp.update(joining=False, slot=None, sends=0, next=0.0, synced=False,
                              data_done=False)
                reply_attrs = [header(pid)]
                if mtype == 0x0001:
                    reply_attrs.insert(0, xor_mapped(*peer))
                elif mtype == 0x080A:
                    reply_attrs.insert(0, attr(0x909D, struct.pack(">I", 0x40000)))
                    # Finalized: the transport is CONNECTED and may carry
                    # Multiplayer traffic, so the join can start.
                    mp.update(joining=True, next=time.time() + 0.3)
                send(peer, message(mtype | 0x0100, txn, reply_attrs))
            elif mtype & 0x0110 == 0x0100 and txn == own_txn:
                answered = True
                print("  our request was answered", flush=True)


if __name__ == "__main__":
    main()
