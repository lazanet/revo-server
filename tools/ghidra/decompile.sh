#!/bin/sh
# Decompile functions by address out of a project `import.sh` already built.
#
#   decompile.sh <project-dir> <name> <binary> <out.c> <addr>...
#
# Any address inside a function works; the containing function is what comes
# back. An address with no function means the seed list missed it, which is a
# fact about the seeds and not about the client.
set -eu
proj=$1; name=$2; bin=$3; out=$4; shift 4
ghidra=${GHIDRA_HOME:-$HOME/ghidra_12.1.3_PUBLIC}
work=$(cd "$proj/.." && pwd)

exec docker run --rm \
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
    -postScript DecompileList.java "/work/$out" "$@" \
    -max-cpu 4
