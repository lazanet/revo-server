#!/bin/sh
# Build the shim for both word sizes, in a container, because the host needs no
# 32-bit toolchain for anything else and a title that runs under a 32-bit
# 32-bit program loader needs a 32-bit shim.
set -e
out="$(cd "$(dirname "$0")" && pwd)"
docker build -q -t pes-dnsshim-build "$out" >/dev/null
docker run --rm -v "$out:/src" -w /src --user "$(id -u):$(id -g)" pes-dnsshim-build sh -c '
    set -e
    gcc      -shared -fPIC -O2 -o dnsshim64.so dnsshim.c -ldl
    gcc -m32 -shared -fPIC -O2 -o dnsshim32.so dnsshim.c -ldl
'
ls -l "$out"/dnsshim32.so "$out"/dnsshim64.so
