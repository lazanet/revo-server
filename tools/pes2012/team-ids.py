#!/usr/bin/env python3
"""Write PES 2012's usable team ids from the install's own team database.

    tools/pes2012/team-ids.py <game_dir> > corpus/pes2012/reference/useable-team-ids.txt

img/dt04.img is an AFS archive of ESYS-wrapped zlib entries. Entry 0x21 is a
container of 23 tables of u16 team ids (the team groups); the same entry of
PES 2013's archive is read the same way by pes_gamedata::pes2013.
"""
import struct
import sys
import zlib


def entry(blob, index):
    off, size = struct.unpack_from("<II", blob, 8 + 8 * index)
    raw = blob[off:off + size]
    assert raw[3:8] == b"WESYS", "not an ESYS entry"
    return zlib.decompress(raw[16:])


def groups(container):
    count = struct.unpack_from("<I", container, 0)[0]
    out = []
    for k in range(count):
        off, size, _ = struct.unpack_from("<III", container, 8 + 12 * k)
        ids = struct.unpack_from("<%dH" % (size // 2), container, off)
        out.append([i for i in ids if i])
    return out


def main():
    game = sys.argv[1]
    blob = open(game + "/img/dt04.img", "rb").read()
    g = groups(entry(blob, 0x21))
    assert len(g) == 23, len(g)
    national = sorted(set().union(*g[0:5]))
    classic = sorted(set().union(*g[5:7]))
    clubs = sorted(set().union(*g[7:18]))
    ids = []
    for part in (national, clubs, classic):
        for i in part:
            if i not in ids:
                ids.append(i)
    print("# PES 2012 team ids for CMD_SET_CURRENTPLAYER useable_team_id (useable_team_size = number of lines below).")
    print("# OBSERVED: the retail install's own team database, img/dt04.img AFS entry 0x21 (ESYS-wrapped zlib, stream at")
    print("# +0x10): a container of 23 tables of u16 team ids, 372 nonzero ids, 335 distinct. Not taken from any server.")
    print("# INFERRED: which tables are usable. PES 2013's usable list was read from its client with national teams =")
    print("# tables 0..4, classic = 5,6, clubs = 7..17; the same tables of this archive hold %d, %d and %d distinct ids" % (len(national), len(classic), len(clubs)))
    print("# (PES 2013's: 81 national, 7 classic), and table 7 is the 20 English clubs in both. Tables 18..22 and any Copa")
    print("# Libertadores teams held in other entries are left out. Not read from")
    print("# the PES 2012 client itself; the client's own verdict is whether Team Select accepts them.")
    print("# Order is irrelevant to the client. At most 400 (the client's list size).")
    print("# Groups, in this order: national (%d), clubs (%d), classic (%d)." % (len(national), len(clubs), len(classic)))
    for i in ids:
        print(i)


main()
