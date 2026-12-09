FROM rust:1-alpine AS builder
RUN apk add --no-cache musl-dev
SHELL ["/bin/ash", "-o", "pipefail", "-c"]
WORKDIR /src
COPY Cargo.toml ./
COPY src ./src
RUN HOST_TARGET="$(rustc -vV | sed -n 's/host: //p')" \
    && RUSTFLAGS="-C target-feature=+crt-static -C strip=symbols" \
       cargo build --release --target "${HOST_TARGET}" \
    && mkdir -p /out \
    && cp "target/${HOST_TARGET}/release/tickets" /out/tickets

FROM gcr.io/distroless/static-debian12:nonroot AS prod
COPY --from=builder --chown=nonroot:nonroot /out/tickets /tickets
USER nonroot
EXPOSE 4005
ENTRYPOINT ["/tickets"]
