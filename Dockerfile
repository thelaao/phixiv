FROM rust:1-bookworm AS builder

WORKDIR /usr/src/phixiv

COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY templates ./templates

RUN cargo build --release --locked

FROM debian:bookworm-slim AS runtime

RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*

COPY --from=builder /usr/src/phixiv/target/release/phixiv /usr/local/bin/phixiv

ENV PORT=3000
ENV RUST_LOG=info

EXPOSE 3000

CMD ["phixiv"]
