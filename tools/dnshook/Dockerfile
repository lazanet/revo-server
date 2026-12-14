# Cross-build environment for the Windows DLL.
#
# The Windows targets need MinGW-w64's import libraries to link, and nothing
# else about this project needs them. Keeping the toolchain in an image means a
# build machine gets no packages installed on it to produce a DLL it cannot run.

FROM rust:1-slim-trixie

RUN apt-get update \
 && apt-get install -y --no-install-recommends mingw-w64 \
 && rm -rf /var/lib/apt/lists/*

# x64 for PES 2021, x86 for PES 2017. Both bitnesses are observed from the
# games' own PE headers.
RUN rustup target add x86_64-pc-windows-gnu i686-pc-windows-gnu

WORKDIR /src
