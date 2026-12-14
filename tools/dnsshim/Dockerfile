# A toolchain that can produce both word sizes. The 32-bit build is the one
# that matters: the titles this project targets run under a 32-bit
# 32-bit program loader, and the host needs no 32-bit toolchain for anything else.
FROM debian:bookworm-slim
RUN apt-get update \
 && apt-get install -y --no-install-recommends gcc gcc-multilib libc6-dev libc6-dev-i386 \
 && rm -rf /var/lib/apt/lists/*
