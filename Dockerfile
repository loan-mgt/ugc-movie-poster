# syntax=docker/dockerfile:1

FROM rust:1.100.1-alpine3.25 AS builder

RUN apk add --no-cache build-base perl
WORKDIR /build

# Build dependencies in their own layer so source-only changes stay fast.
COPY Cargo.toml Cargo.lock ./
RUN mkdir -p src \
    && printf 'fn main() {}\n' > src/main.rs \
    && cargo build --release --locked \
    && rm -rf src

COPY src ./src
# COPY can preserve older timestamps than the dummy source above; touch the
# real entry point so Cargo always rebuilds the binary with the actual code.
RUN touch src/main.rs \
    && cargo build --release --locked \
    && mkdir -p /build/data \
    && touch /build/data/.keep

FROM scratch

COPY --from=builder --chown=65532:65532 /build/target/release/ugc-poster-watcher /ugc-poster-watcher
COPY --from=builder --chown=65532:65532 /build/data /data

USER 65532:65532
VOLUME ["/data"]
ENTRYPOINT ["/ugc-poster-watcher"]
