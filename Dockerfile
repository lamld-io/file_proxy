# syntax=docker/dockerfile:1

FROM rust:1.93-slim AS builder
WORKDIR /app

COPY Cargo.toml Cargo.lock ./
COPY src ./src

RUN cargo build --release

FROM debian:bookworm-slim
WORKDIR /app

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*

COPY --from=builder /app/target/release/rust_file_proxy /usr/local/bin/rust_file_proxy

ENV PORT=3000
ENV BASE_URL=https://203.113.174.119:30908

EXPOSE 3000

CMD ["rust_file_proxy"]
