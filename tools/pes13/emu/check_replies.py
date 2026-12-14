#!/usr/bin/env python3
"""Hold every PES 2013 reply to the client's own code, under emulation.

    check_replies.py                    # every reply this server renders
    check_replies.py --capture X.jsonl  # every server->client payload in a capture
    check_replies.py --command CMD_GET_PLAYERINFO   # one command, every getter

For each reply it runs, in the dumped client (see client.py):

1. the record constructor, ``FUN_00ce5180`` - a reply that fails here is
   dropped whole by a real client, which then times the request out;
2. the router's own reads: ``msg`` through ``FUN_00ce6140``'s neighbour
   ``FUN_00ce5b10`` and ``rqid`` through ``FUN_00ce5700`` - a SENDRECV handle
   accepts a reply only on both;
3. where the static pairing (corpus/pes2013/reference/reply-fields.txt) names a
   single consumer, that consumer, with every getter it calls logged. A field
   it asks for and does not find is left at the client's default; a field we
   send and it never asks for is noise.

Evidence grade: OBSERVED for what the client's parser and getters do with the
bytes, since the code is the client's. The consumer's ``this`` is a zeroed
buffer, so any branch that depends on the object's prior state takes its zero
path; say "the consumer read X" and not "the scene accepted the reply".

Needs Unicorn: ``pip install --target ~/.cache/pes-emu/deps unicorn`` and
``PYTHONPATH=~/.cache/pes-emu/deps``.
"""
import argparse
import collections
import json
import os
import re
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.abspath(os.path.join(HERE, "..", "..", ".."))
sys.path.insert(0, HERE)
from client import Client, Fault  # noqa: E402

REPLY_FIELDS = os.path.join(REPO, "corpus", "pes2013", "reference", "reply-fields.txt")


def consumers():
    """Command -> consumer address, where the pairing names exactly one."""
    out, command = {}, None
    for line in open(REPLY_FIELDS):
        if line.startswith("CMD_") or line.startswith("MSG_"):
            command = line.strip()
        m = re.match(r"\s+consumer:\s+(FUN_[0-9a-f]+)\s*$", line)
        if m and command:
            out[command] = int(m.group(1)[4:], 16)
    return out


def top_keys(payload):
    """The top-level keys of a payload, by the client's tokenizer rules."""
    keys, depth, i, n = [], 0, 0, len(payload)
    expect_key = True
    while i < n:
        c = payload[i]
        if c == '"':
            j = payload.index('"', i + 1)
            i = j + 1
            continue
        if c in "{[":
            depth += 1
        elif c in "}]":
            depth -= 1
        elif c == "," and depth == 0:
            expect_key = True
        elif c == "=" and depth == 0 and expect_key:
            start = payload.rfind(",", 0, i) + 1
            keys.append(payload[start:i])
            expect_key = False
        i += 1
    return keys


def ours():
    out = subprocess.run(
        ["cargo", "run", "-q", "-p", "pes-era-keyvalue", "--example", "pes2013-replies"],
        cwd=REPO, capture_output=True, text=True, check=True,
    ).stdout
    for line in out.splitlines():
        command, index, payload = line.split("\t", 2)
        yield command, payload


def from_capture(path):
    """(msg, payload) for every server->client message in a --raw capture."""
    from Crypto.Cipher import Blowfish
    xor = bytes([0x5B, 0x9F, 0x2E, 0x64])
    key = bytes.fromhex(
        "d8890af066c96b40d701aefc436ff9fec98998167a74483d3914730c5c01c03c"
        "e28e86e589c4a185f8540651d2eca36b5c1a40eec5e9daae"
    )
    cipher = Blowfish.new(key, Blowfish.MODE_ECB)
    streams = collections.OrderedDict()
    for line in open(path):
        line = line.strip()
        if not line:
            continue
        r = json.loads(line)
        if "bytes" in r and r["dir"] == "s2c":
            streams.setdefault((r["conn"], r["port"]), bytearray()).extend(bytes.fromhex(r["bytes"]))
    for (conn, port), raw in streams.items():
        plain = bytes(b ^ xor[i % 4] for i, b in enumerate(raw))
        off, partial = 0, bytearray()
        while off + 8 <= len(plain):
            pid = int.from_bytes(plain[off:off + 2], "big")
            ln = int.from_bytes(plain[off + 2:off + 4], "big")
            body = plain[off + 24:off + 24 + ln]
            off += 24 + ln
            if len(body) < ln or len(body) < 8:
                break
            dec = cipher.decrypt(body[: len(body) // 8 * 8])
            if pid == 0x70:
                partial = bytearray(dec[13:13 + int.from_bytes(dec[4:8], "big")])
                continue
            if pid == 0x71:
                partial += dec[4:4 + int.from_bytes(dec[0:4], "big")]
                continue
            if pid == 0x72:
                partial += dec[4:4 + int.from_bytes(dec[0:4], "big")]
                text = bytes(partial)
            elif pid == 0x60:
                text = dec[9:9 + int.from_bytes(dec[0:4], "big")]
            else:
                continue
            payload = text.split(b"\0")[0].decode("latin1")
            m = re.search(r'(?:^|,)msg="([^"]*)"', payload)
            yield f"{conn}:{port}:{m.group(1) if m else '?'}", payload


def check(client, label, payload, table, verbose=False):
    command = label.split(":")[-1]
    try:
        record = client.parse(payload)
    except Fault as e:
        print(f"FAULT     {label}: {e}  ({len(payload)} bytes: {payload[:80]!r})")
        return True
    if record is None:
        print(f"REJECTED  {label}: the client's parser drops this reply whole")
        return False
    msg, rqid = record.text("msg"), record.num("rqid")
    line = f"parsed    {label}: msg={msg!r} rqid={rqid}"
    consumer = table.get(command)
    if consumer is None:
        print(line)
        return True
    client.phantom.clear()
    try:
        calls = client.consume(consumer, payload)
    except Fault as e:
        print(f"{line}; consumer {consumer:#x} did not finish: {e}")
        return True
    asked = {name.split("[")[0] for name, *_ in calls}
    missing = sorted({name for name, _, found, _ in calls if not found})
    unread = sorted(k for k in top_keys(payload)
                    if k not in asked and k not in ("msg", "rqid", "result", "msgid"))
    leaned = f", over {len(client.phantom)} uncaptured page(s)" if client.phantom else ""
    print(f"{line}; consumer {consumer:#x} asked {len(calls)} fields{leaned}")
    if missing:
        print(f"          asked for and not sent: {', '.join(missing)}")
    if unread:
        print(f"          sent and never asked:   {', '.join(unread)}")
    if verbose:
        for name, kind, found, value in calls:
            print(f"            {name:28} {kind:5} {'found' if found else 'MISSING':8} {value!r}")
    return True


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--capture")
    ap.add_argument("--command")
    args = ap.parse_args()
    client = Client()
    table = consumers()
    source = from_capture(args.capture) if args.capture else ours()
    rejected = 0
    for label, payload in source:
        if args.command and not label.endswith(args.command):
            continue
        if not check(client, label, payload, table, verbose=bool(args.command)):
            rejected += 1
    print(f"-- {rejected} rejected")
    sys.exit(1 if rejected else 0)


if __name__ == "__main__":
    main()
