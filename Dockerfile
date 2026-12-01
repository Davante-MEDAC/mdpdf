FROM rust:1-bookworm AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock* ./
COPY src ./src
COPY templates ./templates
RUN cargo build --release

FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends chromium fonts-dejavu-core ca-certificates \
    && rm -rf /var/lib/apt/lists/*
COPY --from=build /src/target/release/mdpdf /usr/local/bin/mdpdf
WORKDIR /app
ENV CHROME_PATH=/usr/bin/chromium \
    REPORT_NO_SANDBOX=1
ENTRYPOINT ["mdpdf"]
CMD ["--out", "/app/out"]
