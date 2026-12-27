# syntax=docker/dockerfile:1.7

ARG CARGO_CHEF_IMAGE=docker.io/lukemathwalker/cargo-chef:latest-rust-alpine3.24
ARG STATIC_RUNTIME_IMAGE=dhi.io/static:20261020-alpine3.23

FROM ${CARGO_CHEF_IMAGE} AS chef
WORKDIR /app
RUN apk add --no-cache build-base cmake perl pkgconf binutils

FROM chef AS planner
COPY . .
RUN cargo chef prepare --recipe-path recipe.json

FROM chef AS server-builder
COPY --from=planner /app/recipe.json recipe.json
# Cargo leaves a pre-existing target directory, such as a cache mount, untagged and then
# refuses to clean it, which `cargo chef cook` does after building.
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/usr/local/cargo/git \
    --mount=type=cache,target=/app/target,sharing=locked \
    printf 'Signature: 8a477f597d28d172789f06886806bc55\n' > /app/target/CACHEDIR.TAG \
    && CARGO_TARGET_DIR=/app/target cargo chef cook --release -p ferrisflow-server --recipe-path recipe.json
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/usr/local/cargo/git \
    --mount=type=cache,target=/app/target,sharing=locked \
    CARGO_TARGET_DIR=/app/target cargo build --locked --release -p ferrisflow-server --bin ferrisflow \
    && mkdir -p /app/out /data \
    && cp /app/target/release/ferrisflow /app/out/ferrisflow

FROM ${STATIC_RUNTIME_IMAGE} AS server
COPY --from=server-builder --chown=65532:65532 /app/out/ferrisflow /ferrisflow
COPY --from=server-builder --chown=65532:65532 /data /data
ENV IP=0.0.0.0 \
    PORT=8080 \
    DATABASE_URL=sqlite:///data/ferris-workflow.db?mode=rwc
VOLUME ["/data"]
EXPOSE 8080
USER 65532:65532
ENTRYPOINT ["/ferrisflow"]

# The browser app: GPUI compiled to WebAssembly, bundled with trunk.
FROM chef AS web-builder
RUN apk add --no-cache openssl-dev openssl-libs-static \
    && rustup target add wasm32-unknown-unknown
# This runs alongside the server build. Cargo's lock file is outside the registry mount, so two
# stages unpacking crates into the same registry break each other: trunk gets its own.
RUN --mount=type=cache,id=trunk-registry,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/tmp/trunk-target \
    CARGO_TARGET_DIR=/tmp/trunk-target cargo install trunk --locked
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/usr/local/cargo/git \
    --mount=type=cache,target=/app/target,sharing=locked \
    cd crates/ferrisflow-web \
    && CARGO_TARGET_DIR=/app/target trunk build --release --dist /app/out

FROM docker.io/nginxinc/nginx-unprivileged:stable-alpine-slim AS frontend
COPY docker/frontend.conf.template /etc/nginx/templates/default.conf.template
COPY --from=web-builder /app/out/ /usr/share/nginx/html/
ENV FERRIS_WORKFLOW_API_URL=http://server:8080 \
    NGINX_ENVSUBST_FILTER=^FERRIS_WORKFLOW_API_URL$
EXPOSE 8080

# One container: the API and the web app on the same origin.
FROM ${STATIC_RUNTIME_IMAGE} AS fullstack
COPY --from=server-builder --chown=65532:65532 /app/out/ferrisflow /app/ferrisflow
COPY --from=web-builder --chown=65532:65532 /app/out /app/public
COPY --from=server-builder --chown=65532:65532 /data /data
ENV IP=0.0.0.0 \
    PORT=8080 \
    FERRISFLOW_WEB_DIR=/app/public \
    DATABASE_URL=sqlite:///data/ferris-workflow.db?mode=rwc
VOLUME ["/data"]
EXPOSE 8080
USER 65532:65532
ENTRYPOINT ["/app/ferrisflow"]
