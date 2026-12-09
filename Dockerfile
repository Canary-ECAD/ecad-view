# Imagen multi-stage para ECAD View v2 (`ecad-server` + `ecad-ui` WASM).
FROM rust:1.100-bookworm AS builder

WORKDIR /src
RUN rustup target add wasm32-unknown-unknown
RUN cargo install cargo-leptos --locked

COPY . .
RUN cargo leptos build --release --locked

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/*
WORKDIR /app

COPY --from=builder /src/target/release/ecad-server /usr/local/bin/ecad-server
COPY --from=builder /src/target/site /app/site
COPY ecad.toml.example /app/ecad.toml

ENV LEPTOS_OUTPUT_NAME=ecad \
    LEPTOS_SITE_ROOT=/app/site \
    LEPTOS_SITE_ADDR=0.0.0.0:3000

VOLUME ["/data"]
EXPOSE 3000

ENTRYPOINT ["/usr/local/bin/ecad-server"]
CMD ["--config", "/app/ecad.toml", "serve"]
