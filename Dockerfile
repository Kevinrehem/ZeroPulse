FROM rust:1-bookworm AS builder
WORKDIR /app

COPY Cargo.toml Cargo.lock ./
COPY crates ./crates

RUN cargo build --release --locked -p zeropulse-server

FROM debian:bookworm-slim
LABEL org.opencontainers.image.source="https://github.com/Kevinrehem/ZeroPulse"
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --no-create-home --uid 10001 zeropulse
COPY --from=builder /app/target/release/zeropulse-server /usr/local/bin/zeropulse-server

USER zeropulse

EXPOSE 8080/tcp
EXPOSE 3478/udp

ENTRYPOINT ["/usr/local/bin/zeropulse-server"]
