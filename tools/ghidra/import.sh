#!/bin/sh
# Import a dumped PES image into a Ghidra project and seed its functions.
#
# Run once per dump. `decompile.sh` then answers questions against the project
# this leaves behind, in seconds rather than minutes.
#
#   import.sh <project-dir> <name> <dump> <seeds> [base]
#
# Ghidra 12 runs on JDK 21 and the host has 25, so the JDK comes from a
# container and Ghidra itself is bind-mounted from wherever it is installed.
# GHIDRA_HOME overrides that location.
#
# SeedAndDecompile.java's .text extent defaults to PES 2013's; a different
# title's own extent - `seed-functions.py` prints the range it used as a
# `#` comment on its own output - goes in SEED_TEXT_LO/SEED_TEXT_HI rather
# than a forked copy of that script. A packed image whose section table
# survives unpacking with its names overwritten (observed on a PES6 dump,
# 2026-09-30: the sections are real and in the right order, but none is
# named `.text`) needs `seed-functions.py`'s fallback for that case too.
#
# 64-bit images (PES 2018 and later): PROCESSOR=x86:LE:64:default PE_LOADER=1,
# on a dump `tools/pe32-unmap.py` has made loadable (it handles PE32+ as well),
# with seeds from `seed-pdata.py`. PE_LOADER=1 drops the flat binary loader so
# Ghidra reads the section table; the seed script then marks every block
# executable inside SEED_TEXT_LO/SEED_TEXT_HI, which a protected image needs
# because its section names and flags do not say where the code is.
set -eu
proj=$1; name=$2; dump=$3; seeds=$4; base=${5:-0x400000}
ghidra=${GHIDRA_HOME:-$HOME/ghidra_12.1.3_PUBLIC}
work=$(cd "$(dirname "$dump")" && pwd)

processor=${PROCESSOR:-x86:LE:32:default}
if [ -n "${PE_LOADER:-}" ]; then
  loader_args=""
else
  loader_args="-loader BinaryLoader -loader-baseAddr $base"
fi

mkdir -p "$proj" "$work/ghidra-home"
exec docker run --rm \
  -v "$ghidra:/ghidra:ro" \
  -v "$work:/work" \
  -v "$(cd "$(dirname "$0")" && pwd):/scripts:ro" \
  -e HOME=/work/ghidra-home \
  -e GHIDRA_MAXMEM="${GHIDRA_MAXMEM:-3G}" \
  ${SEED_TEXT_LO:+-e SEED_TEXT_LO="$SEED_TEXT_LO"} \
  ${SEED_TEXT_HI:+-e SEED_TEXT_HI="$SEED_TEXT_HI"} \
  --user "$(id -u):$(id -g)" \
  eclipse-temurin:21-jdk \
  /ghidra/support/analyzeHeadless "/work/$(basename "$proj")" "$name" \
    -import "/work/$(basename "$dump")" \
    -processor "$processor" \
    $loader_args \
    -noanalysis \
    -scriptPath /scripts \
    -postScript SeedAndDecompile.java "/work/$(basename "$seeds")" /dev/null \
    -max-cpu 6
