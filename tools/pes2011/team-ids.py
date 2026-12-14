#!/usr/bin/env python3
"""Write PES 2011's usable team ids from the install's own team database.

    tools/pes2011/team-ids.py <game_dir> > corpus/pes2011/reference/useable-team-ids.txt

img/dt04.img is an AFS archive of ESYS-wrapped zlib entries. Entry 12 of PES
2010's archive and entry 0x21 of PES 2011's hold a container of u16 team id
tables (44 in PES 2010, 43 in PES 2011). PES 2010's last table equals, as a
set, the 341 ids read from that client's memory, so the last table is the
list taken here, plus any id another table has that it lacks.
"""
import struct
import sys
import zlib


def entry(blob, index):
    off, size = struct.unpack_from("<II", blob, 8 + 8 * index)
    raw = blob[off:off + size]
    assert raw[3:8] == b"WESYS", "not an ESYS entry"
    return zlib.decompress(raw[16:])


def tables(container):
    count = struct.unpack_from("<I", container, 0)[0]
    out = []
    for k in range(count):
        off, size, _ = struct.unpack_from("<III", container, 8 + 12 * k)
        ids = struct.unpack_from("<%dH" % (size // 2), container, off)
        out.append([i for i in ids if i])
    return out


def main():
    blob = open(sys.argv[1] + "/img/dt04.img", "rb").read()
    t = tables(entry(blob, 0x21))
    assert len(t) == 43, len(t)
    ids = []
    for i in t[42] + [i for table in t for i in table]:
        if i not in ids:
            ids.append(i)
    assert len(ids) <= 400
    print("# PES 2011 team ids for CMD_SET_CURRENTPLAYER useable_team_id (useable_team_size = number of lines below).")
    print("# OBSERVED: the retail install's own team database, img/dt04.img AFS entry 0x21 (ESYS-wrapped zlib, stream at")
    print("# +0x10): a container of 43 tables of u16 team ids. Not taken from any server.")
    print("# INFERRED: that the last table (%d nonzero ids, %d distinct) is the usable set. In PES 2010's archive the" % (len(t[42]), len(set(t[42]))))
    print("# last of 44 tables is, as a set, exactly the 341 ids read out of that client's memory (category 0x2b), and it")
    print("# is the largest table there as here. The union of all 43 tables adds one id (3040) to it; that id is kept, since")
    print("# an extra id in the list the client checks against can only allow a team, not refuse one.")
    print("# READ (0x513680, the reader of useable_team_size / useable_team_id[i]): the ids go into a 400-entry buffer, so")
    print("# at most 400. Order is irrelevant to the client.")
    for i in ids:
        print(i)


main()
