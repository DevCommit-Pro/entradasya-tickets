FROM rust:1.100.0-slim-bookworm AS build

WORKDIR /src

COPY Cargo.toml ./
COPY src ./src

RUN cargo build --release

FROM debian:bookworm-slim AS runtime

RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 app

WORKDIR /app

COPY --from=build /src/target/release/tickets /app/tickets

USER app

EXPOSE 4005

ENTRYPOINT ["/app/tickets"]