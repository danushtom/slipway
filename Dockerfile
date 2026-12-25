# syntax=docker/dockerfile:1

# ---- The web interface ----
FROM node:24-slim AS web
WORKDIR /web
COPY web/package.json web/package-lock.json ./
RUN npm ci
COPY web/ ./
RUN npm run build

# ---- The server ----
FROM rust:1-slim-trixie AS server
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY runner/ runner/
COPY server/ server/
# The caches make later builds much faster and never end up in the image.
RUN --mount=type=cache,target=/usr/local/cargo/registry --mount=type=cache,target=/src/target \
    cargo build --release --locked --workspace && cp target/release/slipway target/release/slipway-runner /

# ---- The runner for pipelines ----
FROM debian:trixie-slim AS runner
RUN apt-get update \
    && apt-get install --yes --no-install-recommends ca-certificates docker-cli git tini \
    && rm -rf /var/lib/apt/lists/*
COPY --from=server /slipway-runner /usr/local/bin/slipway-runner
ENTRYPOINT ["tini", "--", "slipway-runner"]

# ---- What runs ----
FROM debian:trixie-slim AS slipway
# Git does the work behind repositories. Version 2.41 or newer is needed; this has 2.47.
RUN apt-get update \
    && apt-get install --yes --no-install-recommends ca-certificates git tini \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --uid 10001 --create-home slipway \
    && install --directory --owner slipway /data
COPY --from=server /slipway /usr/local/bin/slipway
COPY --from=web /web/dist /app/web
ENV SLIPWAY_ADDR=0.0.0.0:4000 SLIPWAY_WEB_DIR=/app/web SLIPWAY_DATA_DIR=/data
USER slipway
VOLUME /data
EXPOSE 4000
HEALTHCHECK --interval=15s --timeout=5s --start-period=30s CMD ["slipway", "check"]
# tini clears up after the background jobs that Git leaves behind.
ENTRYPOINT ["tini", "--", "slipway"]
