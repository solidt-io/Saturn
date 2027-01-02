FROM oven/bun:1.4.4 AS web
WORKDIR /src
COPY package.json bun.lock tsconfig.base.json ./
COPY tests/package.json tests/
COPY packages/mobile/package.json packages/mobile/
COPY packages/protocol packages/protocol
COPY packages/desktop packages/desktop
RUN bun install --frozen-lockfile && bun --filter @saturn/desktop build:spaces

FROM rust:alpine AS build
RUN apk add --no-cache musl-dev
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates crates
COPY --from=web /src/packages/desktop/dist-spaces /web
RUN SATURN_SPACES_UI=/web cargo build --release --locked -p saturn-spaces && mkdir /data && chown 10001:10001 /data

FROM scratch
COPY LICENSE /LICENSE
COPY --from=build /src/target/release/saturn-spaces /saturn-spaces
COPY --from=build --chown=10001:10001 /data /data
USER 10001:10001
VOLUME ["/data"]
EXPOSE 7490
ENTRYPOINT ["/saturn-spaces","--data","/data"]
CMD ["serve","0.0.0.0:7490"]
