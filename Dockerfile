FROM rust:1-alpine AS builder
RUN apk add --no-cache musl-dev
SHELL ["/bin/ash", "-o", "pipefail", "-c"]
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src ./src
RUN HOST_TARGET="$(rustc -vV | sed -n 's/host: //p')" \
    && RUSTFLAGS="-C target-feature=+crt-static -C strip=symbols" \
       cargo build --locked --release --target "${HOST_TARGET}" \
    && mkdir -p /out \
    && cp "target/${HOST_TARGET}/release/tickets" /out/tickets
COPY healthcheck.rs ./healthcheck.rs
RUN rustc -C target-feature=+crt-static -C strip=symbols healthcheck.rs -o /out/healthcheck

FROM gcr.io/distroless/static-debian12:nonroot AS prod
LABEL org.opencontainers.image.source="https://github.com/DevCommit-Pro/entradasya-tickets"
COPY --from=builder --chown=nonroot:nonroot /out/tickets /tickets
COPY --from=builder --chown=nonroot:nonroot /out/healthcheck /healthcheck
USER nonroot
EXPOSE 4005
ENTRYPOINT ["/tickets"]
