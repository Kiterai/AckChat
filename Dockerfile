# syntax=docker/dockerfile:1
FROM postgres:17-alpine AS database
ADD https://github.com/pgvector/pgvector.git#v0.8.3 /tmp/pgvector
RUN apk add --no-cache --virtual .pgvector-build build-base \
    && make -C /tmp/pgvector with_llvm=no OPTFLAGS="" \
    && make -C /tmp/pgvector with_llvm=no install \
    && rm -rf /tmp/pgvector \
    && apk del .pgvector-build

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
COPY tests/compose.mjs tests/sandbox.mjs ./
CMD ["node", "compose.mjs"]

FROM verification AS vector-benchmark
RUN apt-get update && apt-get install -y --no-install-recommends postgresql-client \
    && rm -rf /var/lib/apt/lists/*
COPY tests/vector-benchmark.mjs ./
COPY migrations/ migrations/
ENTRYPOINT ["node", "vector-benchmark.mjs"]
CMD ["search"]

FROM docker:28-cli AS docker-cli

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates tzdata default-jre-headless graphviz fonts-noto-cjk util-linux \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 ackchat && mkdir /data && chown ackchat /data
WORKDIR /app
ENV WEB_ROOT=/app/web LISTEN_ADDR=0.0.0.0:8080
COPY --from=server /build/target/release/ackchat /usr/local/bin/ackchat
COPY --from=docker-cli /usr/local/bin/docker /usr/local/bin/docker
COPY docker/entrypoint.sh /usr/local/bin/ackchat-entrypoint
COPY --from=web /build/dist/ web/
ADD --checksum=sha256:e620ae095a2ba0134d3c33fd5ae34ff01e785f3df1796c0898802b8761a033a8 \
    https://repo.maven.apache.org/maven2/net/sourceforge/plantuml/plantuml/1.2026.6/plantuml-1.2026.6.jar /opt/plantuml/plantuml.jar
RUN chmod 644 /opt/plantuml/plantuml.jar
USER ackchat
EXPOSE 8080
ENTRYPOINT ["/bin/sh", "/usr/local/bin/ackchat-entrypoint"]
CMD ["ackchat"]
