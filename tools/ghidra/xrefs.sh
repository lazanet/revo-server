#!/bin/sh
# Every reference to an address, from Ghidra's own reference model.
#
#   xrefs.sh <project-dir> <name> <binary> <addr>...
#
# Prints Xrefs.java's report on stdout. `tools/xref-pe32.py` cannot see a
# `call rel32`; this can. See Xrefs.java's header.
set -eu
proj=$1; name=$2; bin=$3; shift 3
ghidra=${GHIDRA_HOME:-$HOME/ghidra_12.1.3_PUBLIC}
work=$(cd "$proj/.." && pwd)

docker run --rm \
  -v "$ghidra:/ghidra:ro" \
  -v "$work:/work" \
  -v "$(cd "$(dirname "$0")" && pwd):/scripts:ro" \
  -e HOME=/work/ghidra-home \
  -e GHIDRA_MAXMEM="${GHIDRA_MAXMEM:-3G}" \
  --user "$(id -u):$(id -g)" \
  eclipse-temurin:21-jdk \
  /ghidra/support/analyzeHeadless "/work/$(basename "$proj")" "$name" \
    -process "$bin" -noanalysis \
    -scriptPath /scripts \
    -postScript Xrefs.java "$@" \
    -max-cpu 4
