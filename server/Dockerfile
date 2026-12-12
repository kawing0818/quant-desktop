# Multi-stage Dockerfile for quant-server (build from repository root):
#   docker build -f server/Dockerfile -t quant-server .

FROM rust:1-bookworm AS builder
WORKDIR /app

# Copy workspace manifests & source crates
COPY Cargo.toml Cargo.lock* ./
COPY crates/quant-core ./crates/quant-core
COPY server ./server

# Create a minimal stub for src-tauri so Cargo workspace resolution succeeds without GTK/WebKit
RUN mkdir -p src-tauri/src && \
    printf '[package]\nname = "quant-desktop"\nversion = "0.0.0"\nedition = "2021"\n[lib]\npath = "src/lib.rs"\n' > src-tauri/Cargo.toml && \
    touch src-tauri/src/lib.rs

RUN cargo build --release --package quant-server

FROM debian:bookworm-slim AS runtime
RUN apt-get update && \
    apt-get install -y --no-install-recommends ca-certificates tzdata && \
    rm -rf /var/lib/apt/lists/*

WORKDIR /app
COPY --from=builder /app/target/release/quant-server /usr/local/bin/quant-server
# Copy pre-built mobile PWA assets (built via `npm run build:mobile` -> `dist-mobile/`)
COPY dist-mobile ./dist-mobile

ENV BIND_ADDR=0.0.0.0:8080 \
    DB_PATH=/data/quant-server.db \
    STATIC_DIR=/app/dist-mobile \
    ALLOW_REGISTRATION=true \
    ARCHIVE_ENABLED=true \
    RUST_LOG=info

VOLUME ["/data"]
EXPOSE 8080

ENTRYPOINT ["/usr/local/bin/quant-server"]
