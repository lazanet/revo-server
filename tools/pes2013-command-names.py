#!/usr/bin/env python3
"""Every command name in a PES 2013 image, scanned from its string pool.

`corpus/pes2013/reference/command-requests.txt` is built by attributing a name
to the state machine that pushes it, so a name whose machine the extractor did
not resolve is missing from it entirely. That file has 174 names; the image has
373, and `CMD_SET_PLAYERPROFILE` - a command a retail client demonstrably sends
-- is one of the ones it omits.

This is the cruder and more complete list: a NUL-terminated `CMD_`/`MSG_` name in
the image is a name the client knows. It says nothing about what the command
sends or reads, which is what the other file is for. It is the right source for
one question only: whether this server knows a name the client can utter, since
a name it does not know is refused whatever the command means.

Usage: pes2013-command-names.py <image> > command-names.txt
"""
import re
import sys

data = open(sys.argv[1], "rb").read()
names = sorted({
    m.group(1).decode()
    for m in re.finditer(rb"\x00((?:CMD|MSG)_[A-Z0-9_]{2,60})\x00", data)
})
print("# Command names scanned from the PES 2013 image's string pool.")
print("# Regenerate with tools/pes2013-command-names.py; see that file for what")
print("# this list is and is not evidence of.")
print(f"# {len(names)} names")
for n in names:
    print(n)
