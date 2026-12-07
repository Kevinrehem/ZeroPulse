FROM rust:1.83-bookworm AS builder
WORKDIR /app

COPY Cargo.toml ./
COPY crates ./crates

RUN cargo build --release -p zeropulse-server

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/*
COPY --from=builder /app/target/release/zeropulse-server /usr/local/bin/zeropulse-server

EXPOSE 8080/tcp
EXPOSE 3478/udp

ENTRYPOINT ["/usr/local/bin/zeropulse-server"]
