# Meno in the browser (`meno web`). The library and settings live in the /data volume.
#
#   docker build -t meno .
#   docker run -d -p 7878:7878 -v meno-data:/data -e MENO_WEB_TOKEN=change-me-please meno
#
# The server listens on all interfaces inside the container, so it requires
# MENO_WEB_TOKEN. Put a TLS-terminating reverse proxy in front of it.
FROM rust:1-bookworm AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
RUN cargo build --release -p meno-tui

FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates tesseract-ocr tesseract-ocr-spa tesseract-ocr-fra \
       tesseract-ocr-deu tesseract-ocr-por tesseract-ocr-ita \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --create-home --home-dir /data meno
COPY --from=build /src/target/release/meno /usr/local/bin/meno
USER meno
VOLUME /data
EXPOSE 7878
ENTRYPOINT ["meno", "web", "--bind", "0.0.0.0:7878", "--db", "/data/meno.db", "--config", "/data/config.toml"]
