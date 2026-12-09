# syntax=docker/dockerfile:1
FROM node:24-bookworm-slim AS web
WORKDIR /src
COPY package.json package-lock.json ./
COPY apps/web/package.json apps/web/package.json
RUN npm ci
COPY apps/web apps/web
COPY examples examples
RUN npm run build

FROM rust:1.100.1-bookworm AS api
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY apps/api apps/api
RUN cargo build --release --locked -p actions-api

FROM docker:29-cli AS docker-cli
FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/*
COPY --from=docker-cli /usr/local/bin/docker /usr/local/bin/docker
COPY --from=docker-cli /usr/local/libexec/docker/cli-plugins/docker-buildx /usr/local/libexec/docker/cli-plugins/docker-buildx
COPY --from=api /src/target/release/actions-api /usr/local/bin/actions-api
COPY --from=web /src/apps/web/dist /opt/actions/web
ENV ACTIONS_BIND=127.0.0.1:8080 \
    ACTIONS_PUBLIC_URL=http://localhost:8080 \
    ACTIONS_WEB_DIR=/opt/actions/web \
    ACTIONS_DATA_DIR=/var/lib/actions
WORKDIR /var/lib/actions
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s CMD curl --fail --silent http://127.0.0.1:8080/api/health || exit 1
ENTRYPOINT ["actions-api"]
