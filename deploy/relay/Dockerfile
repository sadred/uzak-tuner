# Uzak Tuner relay — üretim imajı
#
# Çok aşamalı derleme: Rust toolchain'i yalnız derleme aşamasında kalır, sonuç ~20 MB'lık
# distroless benzeri bir Debian slim imajıdır. Relay durumsuzdur (lobiler RAM'de), bu yüzden
# kalıcı birim gerekmez; yeniden başlatma yalnız aktif lobileri düşürür.

ARG RUST_IMAGE=rust:1-slim-bookworm

FROM ${RUST_IMAGE} AS build
WORKDIR /src

# rustls/ring derlemesi için C araç zinciri gerekir (slim imajda yok).
RUN apt-get update \
 && apt-get install -y --no-install-recommends build-essential pkg-config cmake perl \
 && rm -rf /var/lib/apt/lists/*

# Bağımlılık önbelleği için önce manifestler
COPY Cargo.toml Cargo.lock ./
COPY crates/protocol/Cargo.toml crates/protocol/Cargo.toml
COPY crates/secure/Cargo.toml  crates/secure/Cargo.toml
COPY crates/relay/Cargo.toml   crates/relay/Cargo.toml
COPY crates/cli/Cargo.toml     crates/cli/Cargo.toml
COPY crates/dpdu-api/Cargo.toml crates/dpdu-api/Cargo.toml
COPY crates/doip/Cargo.toml    crates/doip/Cargo.toml
COPY crates/l2net/Cargo.toml   crates/l2net/Cargo.toml
COPY crates/driver/Cargo.toml  crates/driver/Cargo.toml
COPY crates/dpdu-proxy/Cargo.toml crates/dpdu-proxy/Cargo.toml
COPY crates/dpdu-abi/Cargo.toml crates/dpdu-abi/Cargo.toml
COPY crates/agent/Cargo.toml   crates/agent/Cargo.toml
COPY crates/fake-vendor/Cargo.toml crates/fake-vendor/Cargo.toml
COPY crates/fake-passthru/Cargo.toml crates/fake-passthru/Cargo.toml
COPY crates/helper/Cargo.toml  crates/helper/Cargo.toml
COPY crates/j2534-proxy/Cargo.toml crates/j2534-proxy/Cargo.toml

# Kaynaklar
COPY crates ./crates

# Yalnız relay ikilisi (ajan/operator Windows'ta çalışır, imaja girmez).
# DİKKAT: derleme hatası yutulmaz — strip başarısız olsa bile build hatası imajı düşürür.
RUN cargo build --release --locked --bin ut-relay \
 && (strip target/release/ut-relay 2>/dev/null || echo "strip yok, semboller kalıyor") \
 && ls -l target/release/ut-relay

FROM debian:12-slim AS runtime
LABEL org.opencontainers.image.title="uzak-tuner-relay" \
      org.opencontainers.image.description="Uzak Tuner relay (WebSocket lobi + tünel yönlendirme)" \
      org.opencontainers.image.licenses="proprietary"

RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates \
 && rm -rf /var/lib/apt/lists/* \
 && useradd --system --uid 10001 --no-create-home utrelay

COPY --from=build /src/target/release/ut-relay /usr/local/bin/ut-relay

ENV UT_RELAY_ADDR=0.0.0.0:8787 \
    UT_RELAY_HEALTH_ADDR=127.0.0.1:8787 \
    RUST_LOG=info

USER 10001
EXPOSE 8787

# Kabuk araçlarına bağımlı değil: ikilinin kendi --healthcheck modu /health'i yoklar.
HEALTHCHECK --interval=30s --timeout=5s --start-period=5s --retries=3 \
    CMD ["/usr/local/bin/ut-relay", "--healthcheck"]

ENTRYPOINT ["/usr/local/bin/ut-relay"]
