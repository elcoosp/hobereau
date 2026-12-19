# The reference REAPI cache server's container image (HM-100 scope:
# "Dockerfile, systemd, launchd"). The image runs the reference server
# binary (`hbr-casproxy`'s `ReapiCasServer` is a library noun; the
# `hobereau cache serve` CLI verb fronts it) over an unprivileged user,
# with the cache root the only writable volume.
#
# Build:  docker build -t hobereau-cache -f packaging/cache-server/Dockerfile .
# Run:    docker run --rm -p 8980:8980 -v cache-data:/var/cache/hobereau \
#           hobereau-cache --root /var/cache/hobereau --quota-bytes 0 \
#           --token-env HBR_CACHE_TOKEN
#
# The token is read from the environment at start (never baked into the
# image, never logged — HM-100 A3); leaving HBR_CACHE_TOKEN unset runs
# the anonymous posture (reads and writes open — the trusted-network
# default).

FROM rust:1.99.1 AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock rust-toolchain.toml ./
COPY crates ./crates
COPY xtask ./xtask
COPY bench ./bench
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    CARGO_PROFILE_RELEASE_DEBUG=0 cargo build --release -p hbr-cli

FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*
COPY --from=build /src/target/release/hobereau /usr/local/bin/hobereau
RUN useradd --system --home /var/cache/hobereau hobereau \
    && mkdir -p /var/cache/hobereau \
    && chown hobereau:hobereau /var/cache/hobereau
USER hobereau
ENV HBR_CACHE_ROOT=/var/cache/hobereau
EXPOSE 8980
ENTRYPOINT ["/usr/local/bin/hobereau", "cache", "serve", "--root", "/var/cache/hobereau", "--port", "8980"]
