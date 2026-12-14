#!/bin/sh
# Run the checks .github/workflows/ci.yml runs (format, clippy, build, tests)
# in the pes-dnshook-build container, before pushing. Exit status is the first
# failing step's. The Windows leg of CI is not covered.
#
#   tools/ci-local.sh            # all four steps
#   TARGET_DIR=/path/to/target/docker-linux tools/ci-local.sh
#                                # share a build cache from a git worktree
#
# Uses target/docker-linux like the other container builds, -j 2 to keep
# memory down (JOBS overrides), and no incremental cache.
set -eu
REPO=$(cd "$(dirname "$0")/.." && pwd)
SHARE=""
if [ -n "${TARGET_DIR:-}" ]; then
    mkdir -p "$REPO/target/docker-linux"
    SHARE="-v $TARGET_DIR:/w/target/docker-linux"
fi
# shellcheck disable=SC2086
exec docker run --rm -v "$REPO":/w $SHARE -w /w -e CARGO_TARGET_DIR=/w/target/docker-linux \
    -e CARGO_INCREMENTAL=0 -e JOBS="${JOBS:-2}" --entrypoint sh pes-dnshook-build -c '
    set -e
    rustup component add rustfmt clippy >/dev/null 2>&1 || true
    echo "== fmt";    cargo fmt --all -- --check
    echo "== clippy"; cargo clippy --workspace --all-targets -j "$JOBS" -- -D warnings
    echo "== build";  cargo build --workspace -j "$JOBS"
    echo "== test";   cargo test --workspace --no-fail-fast -j "$JOBS"
    echo "== all checks passed"'
