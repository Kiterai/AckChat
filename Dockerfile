FROM node:24-bookworm-slim AS web
WORKDIR /build
COPY web/package*.json ./
RUN npm ci
COPY web/ ./
RUN npm run build

FROM rust:1.95-bookworm AS rust-source
WORKDIR /build
COPY Cargo.toml Cargo.lock ./
COPY migrations/ migrations/
COPY src/ src/

FROM rust-source AS rust-tests
RUN cargo test --locked --no-run
CMD ["cargo", "test", "--locked", "--offline"]

FROM rust-source AS server
RUN cargo build --release --locked

FROM node:24-bookworm-slim AS verification
WORKDIR /checks
COPY tests/compose.mjs ./
CMD ["node", "compose.mjs"]

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates tzdata plantuml graphviz fonts-noto-cjk \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 ackchat && mkdir /data && chown ackchat /data
WORKDIR /app
ENV WEB_ROOT=/app/web LISTEN_ADDR=0.0.0.0:8080
COPY --from=server /build/target/release/ackchat /usr/local/bin/ackchat
COPY --from=web /build/dist/ web/
USER ackchat
EXPOSE 8080
CMD ["ackchat"]
