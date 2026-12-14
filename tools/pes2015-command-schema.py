#!/usr/bin/env python3
"""PES 2015 and PES 2016 command schemas, in command-schema.txt's form.

PES 2015 and PES 2016 carry PES 2017's generated codecs (the `commandautomake`
classes). PES 2015's string block has one difference: the request fields come
first, then a single `msgid`, then the reply fields, where PES 2017's block has
a `msgid` before each half. `pes2017-command-schema.py` therefore puts the
whole request under `reads:` and only `rqid` under `sends:` for PES 2015;
PES 2016's block is laid out as PES 2017's. This script runs it
and splits each block at the `msgid`: the part before it is what the client
sends (`rqid`, `svrtype`, `client` and the request fields), the part after it
is what it reads back (`rqid` and the reply fields, beginning `result`).

    pes2015-command-schema.py <exe> > corpus/pes2015/reference/command-schema.txt

A command with no `msgid` in its block is a record the room members exchange
on the game relay; it keeps its single list as both halves, as the extractor
prints it.
"""
import os
import subprocess
import sys

here = os.path.dirname(os.path.abspath(__file__))
out = subprocess.run(
    [sys.executable, "-I", os.path.join(here, "pes2017-command-schema.py"), sys.argv[1]],
    capture_output=True,
    text=True,
    check=True,
).stdout

def fields_of(line):
    return [f.strip() for f in line.split(":", 1)[1].split(",") if f.strip()]


sends = None
for line in out.splitlines():
    if line.startswith("CMD_"):
        print(line.strip())
    elif line.strip().startswith("sends:"):
        sends = fields_of(line)
    elif line.strip().startswith("reads:"):
        reads = fields_of(line)
        # PES 2016's block is laid out as PES 2017's, and the extractor has
        # already split it. PES 2015's has one `msgid` and an empty first half.
        if sends == ["rqid"] and "msgid" in reads:
            at = reads.index("msgid")
            sends, reads = reads[:at], ["rqid"] + reads[at + 1 :]
        print("    sends: " + ", ".join(sends))
        print("    reads: " + ", ".join(reads))
