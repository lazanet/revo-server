#!/bin/sh
# Build the resolver hook for both Windows targets, and verify the export table
# of what came out. A proxy DLL with a missing or decorated export loads and
# then fails at the first call, which looks like a game crash rather than a
# build problem, so the check runs here and not later.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
image=pes-dnshook-build

docker build -t "$image" "$here"

# A reference dinput8.dll (DINPUT8_REFERENCE), when given, is the export list
# the completeness check below compares against. They are copied to a path
# without spaces first, because a bind mount argument cannot carry one.
staging=$(mktemp -d)
trap 'rm -rf "$staging"' EXIT
if [ -n "${DINPUT8_REFERENCE:-}" ] && [ -f "$DINPUT8_REFERENCE" ]; then
    cp "$DINPUT8_REFERENCE" "$staging/" 2>/dev/null || true
fi

docker run --rm \
    -v "$repo:/src" \
    -v "$staging:/reference:ro" \
    -e CARGO_TARGET_DIR=/src/target/docker \
    "$image" sh -eu -c '
        for target in x86_64-pc-windows-gnu i686-pc-windows-gnu; do
            cargo build --release -p pes-dnshook --target "$target"
            cargo build --release -p pes-dnshook --bin dnshook-smoke --target "$target"
        done

        for target in x86_64-pc-windows-gnu i686-pc-windows-gnu; do
            dll=/src/target/docker/$target/release/pes_dnshook.dll
            echo "=== $target ==="
            case $target in
                x86_64-*) objdump=x86_64-w64-mingw32-objdump ;;
                *)        objdump=i686-w64-mingw32-objdump ;;
            esac
            $objdump -p "$dll" | sed -n "/\[Ordinal\/Name Pointer\] Table/,/^$/p"
        done

        # A proxy that exports less than the library it stands in for does not
        # fail at load. The loader binds each missing import to a stub, and the
        # process aborts whenever something first calls one. That is a startup
        # crash with no fault and no message, so it is checked here instead.
        if [ -f /reference/dinput8.dll ]; then
            exports() {
                x86_64-w64-mingw32-objdump -p "$1" \
                    | sed -n "/\[Ordinal\/Name Pointer\] Table/,/^$/p" \
                    | awk "/base\[/ {print \$NF}" | sort
            }
            exports /reference/dinput8.dll > /tmp/want
            exports /src/target/docker/x86_64-pc-windows-gnu/release/pes_dnshook.dll > /tmp/have
            missing=$(comm -23 /tmp/want /tmp/have)
            if [ -n "$missing" ]; then
                echo "INCOMPLETE proxy for dinput8.dll, missing:"
                echo "$missing"
                exit 1
            fi
            echo "=== dinput8.dll export surface is complete ==="
        fi

        chown -R '"$(id -u):$(id -g)"' /src/target/docker
    '
