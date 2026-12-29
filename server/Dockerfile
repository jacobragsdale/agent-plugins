# From the workspace root with the packed Basis UI as a named context
# docker build -f server/Dockerfile --build-context basis-dist=../basis-ui-dist -t marketplace-api .
FROM rust:1-bookworm AS rust
WORKDIR /build
ENV CARGO_BUILD_JOBS=4
RUN apt-get update && apt-get install -y --no-install-recommends musl-tools libclang-dev libkrb5-dev \
    && rustup target add x86_64-unknown-linux-musl
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY schemas ./schemas
COPY marketplace/skills ./marketplace/skills
COPY server/Cargo.toml ./server/
COPY server/src/main.rs ./server/src/
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/build/target \
    cargo build --locked --release -p agent-plugins-cli --bin agent-plugins --target x86_64-unknown-linux-musl \
    && install -m 0755 target/x86_64-unknown-linux-musl/release/agent-plugins /agent-plugins \
    && tar -C / -czf /agent-plugins.tar.gz agent-plugins
COPY server/migrations ./server/migrations
COPY server/src ./server/src
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/build/target \
    cargo build --locked --release -p agent-plugins-server --features kerberos \
    && install -m 0755 target/release/agent-plugins-server /marketplace

FROM node:26-bookworm-slim AS web
WORKDIR /build/agent-plugins
# PORT: point pnpm at the firm's internal npm feed (mount .npmrc as a BuildKit secret and set
# NODE_EXTRA_CA_CERTS for the corporate CA), then drop the `basis-dist` context mount and
# `scripts/website-pnpmfile.cjs` once `@basis/ui` is published to that feed.
RUN npm install --global pnpm@12.18.0
COPY scripts/website-pnpmfile.cjs ./scripts/website-pnpmfile.cjs
COPY website/package.json website/pnpm-lock.yaml website/pnpm-workspace.yaml ./website/
RUN --mount=type=cache,target=/root/.local/share/pnpm/store \
    --mount=from=basis-dist,source=basis-ui.tgz,target=/build/basis-ui-dist/basis-ui.tgz \
    cd website && pnpm install --frozen-lockfile --config.pnpmfile=../scripts/website-pnpmfile.cjs
COPY website ./website
RUN cd website && node_modules/.bin/vp build

FROM debian:bookworm-slim AS runtime
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
    ca-certificates curl krb5-user libgssapi-krb5-2 \
    && groupadd -g 1654 app && useradd -u 1654 -g 1654 -M -s /usr/sbin/nologin app
WORKDIR /app
RUN install -d -o 1654 -g 1654 /app/data
COPY --from=rust /marketplace ./marketplace
COPY --from=rust /agent-plugins ./downloads/linux-x64/agent-plugins
COPY --from=rust /agent-plugins.tar.gz ./downloads/linux-x64/agent-plugins.tar.gz
# CI stages the Windows build here. Local Linux builds can omit it. `sign-release` adds the
# update.json that lets installed helpers update themselves to it.
RUN --mount=type=bind,source=server/releases,target=/releases \
    if test -f /releases/windows-x64/agent-plugins.exe; then \
        install -Dm644 -t ./downloads/windows-x64 /releases/windows-x64/agent-plugins.exe; \
    fi; \
    if test -f /releases/windows-x64/update.json; then \
        install -Dm644 -t ./downloads/windows-x64 /releases/windows-x64/update.json; \
    fi
COPY --from=web /build/agent-plugins/website/dist ./wwwroot
COPY schemas ./wwwroot/schema
# The pipeline template that the publish skill has people copy into their repository.
COPY ci ./wwwroot/ci
ENV KRB5RCACHEDIR=/tmp
ENV Server__DownloadsPath=/srv/downloads Server__CliDownloadsPath=/app/downloads
USER 1654:1654
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=5s --start-period=30s --retries=3 \
    CMD curl -fsS http://127.0.0.1:8080/api/health || exit 1
ENTRYPOINT ["/app/marketplace"]
