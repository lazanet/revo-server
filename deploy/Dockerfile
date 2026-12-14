# A container for `revoserver` itself, for `deploy/docker-compose.yml`.
#
# Nothing here is required - `docs/setup.md` runs the plain binary directly,
# and that stays the simplest path for one host. This exists for a deployment
# that already runs its infrastructure as containers and wants `revoserver`
# to fit the same pattern, with a health check and a restart policy docker
# understands.

FROM rust:1-slim-trixie AS build
WORKDIR /src
COPY . .
RUN cargo build --release -p pes-server

# A plain base, not `scratch`: the health check below runs `curl` inside the
# container, and `revoserver` itself needs nothing beyond libc.
FROM debian:trixie-slim
RUN apt-get update \
 && apt-get install -y --no-install-recommends curl ca-certificates \
 && rm -rf /var/lib/apt/lists/*
COPY --from=build /src/target/release/revoserver /usr/local/bin/revoserver
WORKDIR /data
ENTRYPOINT ["/usr/local/bin/revoserver"]
