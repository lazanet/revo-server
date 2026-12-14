#!/bin/sh
# Regenerate the PES 2013 protocol surface: every function that calls one of
# the message primitives, plus the decompiled C for all of them.
#
# The C is ~2.2 MB and is deliberately not tracked; only the address list
# (corpus/pes2013/reference/protocol-functions.txt) is. Run this when a
# question needs the bodies.
#
# Usage: protocol-surface.sh <ghidra-project> <program> <dump> <outdir>
# Needs the project already imported - see import.sh and this directory's README.
set -eu
PROJ=$1; PROG=$2; DUMP=$3; OUT=$4
here=$(dirname "$0")
mkdir -p "$OUT"

# The 23 primitives. Codecs and typed accessors (0xce5xxx) encode and decode
# fields; 0x5896f0 sets a request's command name; the 0x588e40-0x589840 and
# 0x58f0xx group are the request-object helpers (pending-reply handle,
# change-edge pair at +0x40/+0x44, name string at +0x48); 0x57c020 is the
# generic request driver and 0x57cd70 its caller-side entry.
PRIMS="0xce5bc0 0xce58e0 0xce5700 0xce5b10 0xce5660 0xce5180 0xce5b80
       0x5896f0 0x5896b0 0x589720 0x5897a0 0x589650 0x589730 0x589740
       0x589760 0x589480 0x588e40 0x589840 0x58f030 0x58f040 0x58f060
       0x57c020 0x57cd70"

sh "$here/xrefs.sh" "$PROJ" "$PROG" "$DUMP" $PRIMS \
  | sed -n 's/.* in FUN_[0-9a-f]* @ \([0-9a-f]*\)$/0x\1/p' \
  | sort -u > "$OUT/protocol_fns.txt"

sh "$here/decompile.sh" "$PROJ" "$PROG" "$DUMP" "$OUT/protocol_all.c" \
   $(cat "$OUT/protocol_fns.txt")
wc -l "$OUT/protocol_fns.txt" "$OUT/protocol_all.c"
