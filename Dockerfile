# syntax=docker/dockerfile:1.7

ARG CARGO_CHEF_IMAGE=docker.io/lukemathwalker/cargo-chef:0.1.79-rust-1.100.1-alpine3.24
ARG STATIC_RUNTIME_IMAGE=dhi.io/static:20261020-alpine3.23

FROM ${CARGO_CHEF_IMAGE} AS chef
WORKDIR /app
RUN apk add --no-cache build-base cmake perl pkgconf binutils

FROM chef AS planner
COPY . .
RUN cargo chef prepare --recipe-path recipe.json

# In both builds `cargo chef cook` compiles the dependencies into the layer itself, not into a cache mount,
# so the layer can be reused until the dependencies change. The builds run side by side and Cargo's lock file is
# outside the registry folders, so each build needs its own registry mounts.
FROM chef AS server-builder
COPY --from=planner /app/recipe.json recipe.json
RUN --mount=type=cache,id=server-registry,target=/usr/local/cargo/registry \
    --mount=type=cache,id=server-git,target=/usr/local/cargo/git \
    cargo chef cook --locked --release -p ferrisflow-server --bin ferrisflow --recipe-path recipe.json
COPY . .
RUN --mount=type=cache,id=server-registry,target=/usr/local/cargo/registry \
    --mount=type=cache,id=server-git,target=/usr/local/cargo/git \
    cargo build --locked --release -p ferrisflow-server --bin ferrisflow \
    && mkdir -p /app/out /data \
    && cp target/release/ferrisflow /app/out/ferrisflow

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

# Prebuilt trunk and the tools it runs. Keep wasm-bindgen at the version in Cargo.lock and wasm-opt at the
# default of trunk: trunk downloads its own copy when a version differs.
FROM scratch AS web-tools-amd64
ADD --checksum=sha256:8c2ace46d7aac385096fee7e6905047a6b449b7917031f2b91e9a1caf437b827 \
    https://github.com/trunk-rs/trunk/releases/download/v0.22.3/trunk-x86_64-unknown-linux-musl.tar.gz /trunk.tar.gz
ADD --checksum=sha256:82d12bb940e2d4e72e0d5605387fc1b8ca179044e012b620f0ce4e7440e8320e \
    https://github.com/wasm-bindgen/wasm-bindgen/releases/download/0.2.129/wasm-bindgen-0.2.129-x86_64-unknown-linux-musl.tar.gz /wasm-bindgen.tar.gz
ADD --checksum=sha256:b5bf1f0eaf17c63ee588ff7a5954dc8f6ce2c26989051c66f24dfe9ece3e46db \
    https://github.com/WebAssembly/binaryen/releases/download/version_131/binaryen-version_131-x86_64-linux.tar.gz /binaryen.tar.gz

FROM scratch AS web-tools-arm64
ADD --checksum=sha256:019e6cf750622bdf6c3e56da1d0913ac63cf0a303a532aa46ad9d61c1b9252a0 \
    https://github.com/trunk-rs/trunk/releases/download/v0.22.3/trunk-aarch64-unknown-linux-musl.tar.gz /trunk.tar.gz
ADD --checksum=sha256:2ed4351c35dd9440308bbb02767d47ea278efe851a52465300f3c94f5b6c2a87 \
    https://github.com/wasm-bindgen/wasm-bindgen/releases/download/0.2.129/wasm-bindgen-0.2.129-aarch64-unknown-linux-musl.tar.gz /wasm-bindgen.tar.gz
ADD --checksum=sha256:ba991f677edd9a21d2bc96c0144bc8ac5b112d4d98a3eb266e075e22e557df2a \
    https://github.com/WebAssembly/binaryen/releases/download/version_131/binaryen-version_131-aarch64-linux.tar.gz /binaryen.tar.gz

FROM web-tools-${TARGETARCH} AS web-tools

# The browser app: GPUI compiled to WebAssembly, bundled with trunk.
FROM chef AS web-builder
RUN rustup target add wasm32-unknown-unknown
COPY --from=web-tools / /tmp/web-tools/
RUN cd /usr/local/bin \
    && tar xzf /tmp/web-tools/trunk.tar.gz trunk \
    && tar xzf /tmp/web-tools/wasm-bindgen.tar.gz --strip-components=1 \
    && tar xzf /tmp/web-tools/binaryen.tar.gz --strip-components=2 binaryen-version_131/bin/wasm-opt \
    && trunk --version && wasm-bindgen --version && wasm-opt --version
COPY --from=planner /app/recipe.json recipe.json
RUN --mount=type=cache,id=web-registry,target=/usr/local/cargo/registry \
    --mount=type=cache,id=web-git,target=/usr/local/cargo/git \
    cargo chef cook --locked --release --target wasm32-unknown-unknown -p ferrisflow-web --recipe-path recipe.json
COPY . .
RUN --mount=type=cache,id=web-registry,target=/usr/local/cargo/registry \
    --mount=type=cache,id=web-git,target=/usr/local/cargo/git \
    cd crates/ferrisflow-web \
    && trunk build --release --locked --dist /app/out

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
