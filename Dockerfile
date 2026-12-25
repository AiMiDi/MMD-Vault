# ==============================================================================
# Dockerfile — 3D Character Model Version Manager (ARM64 NAS / Multi-Arch)
#
# Optimized for both GitHub Actions native ARM64 CI (`ubuntu-24.04-arm`) and
# Mainland China low-RAM (4 GB, e.g. 极空间 Z2Pro RK3568) ARM64 NAS builds:
#   - Configurable image registry mirror via ARG DOCKER_REGISTRY
#     (defaults to docker.1ms.run/library for CN NAS; CI overrides to docker.io/library)
#   - Mainland China APT (Aliyun), NPM (npmmirror), and Cargo sparse (rsproxy.cn)
#     mirrors controlled via ARG USE_CN_MIRRORS (default true; CI sets false)
#   - Dedicated Cargo dependency pre-compile cache layer (re-runs only when
#     Cargo.toml or Cargo.lock changes — accelerates CI & local rebuilds 5-10x)
#   - Low-RAM Node (--max-old-space-size=768) & Cargo (jobs=1, codegen-units=4,
#     lto=false, debug=0) defaults to avoid OOM on 4 GB RAM NAS hosts
#
# Zero GTK / WebKit2GTK / OpenSSL / Blender runtime dependencies!
# ==============================================================================

ARG DOCKER_REGISTRY=docker.1ms.run/library

# ------------------------------------------------------------------------------
# Stage 1: Frontend Web UI Builder (React 19 + TypeScript + Vite 6 + Tailwind v4)
# ------------------------------------------------------------------------------
FROM ${DOCKER_REGISTRY}/node:22-slim AS frontend-builder

ARG USE_CN_MIRRORS=true

# Cap V8 heap to prevent OOM on 4 GB RAM ARM64 NAS hosts
ENV NODE_OPTIONS="--max-old-space-size=768"

WORKDIR /app

# Copy lockfile & package manifest first for Docker layer caching
COPY package.json package-lock.json ./
RUN if [ "${USE_CN_MIRRORS}" = "true" ]; then \
        npm ci --no-audit --no-fund --registry=https://registry.npmmirror.com; \
    else \
        npm ci --no-audit --no-fund; \
    fi

# Copy frontend source files and build static bundle into /app/dist
COPY index.html tsconfig.json tsconfig.node.json vite.config.ts ./
COPY public ./public
COPY src ./src

RUN npm run build

# ------------------------------------------------------------------------------
# Stage 2: Headless Rust Backend Builder (ZERO GTK / WebKit2GTK / OpenSSL deps)
# Matches workspace Cargo.toml rust-version = "1.90"
# ------------------------------------------------------------------------------
FROM ${DOCKER_REGISTRY}/rust:1.90-slim-bookworm AS rust-builder

ARG DEBIAN_FRONTEND=noninteractive
ARG USE_CN_MIRRORS=true
# Low-RAM ARM64 NAS default: 1 parallel job avoids OOM on 4 GB RAM hosts (CI overrides to 4)
ARG CARGO_BUILD_JOBS=1

# Memory-friendly Rust release profile overrides (keep peak compile RAM well under 1.5 GB)
ENV CARGO_PROFILE_RELEASE_CODEGEN_UNITS="4" \
    CARGO_PROFILE_RELEASE_LTO="false" \
    CARGO_PROFILE_RELEASE_DEBUG="0"

# Switch APT to Aliyun HTTP mirror (safe without pre-installed CA certs; GPG-verified)
# Only build-essential & pkg-config are needed (for bundled rusqlite, zstd-sys, ring).
# reqwest uses pure-Rust rustls-tls; Tauri GUI deps are excluded via --no-default-features.
RUN if [ "${USE_CN_MIRRORS}" = "true" ]; then \
        if [ -f /etc/apt/sources.list.d/debian.sources ]; then \
            sed -i 's|http://deb.debian.org|http://mirrors.aliyun.com|g; s|http://security.debian.org|http://mirrors.aliyun.com|g' /etc/apt/sources.list.d/debian.sources; \
        fi; \
        if [ -f /etc/apt/sources.list ]; then \
            sed -i 's|http://deb.debian.org|http://mirrors.aliyun.com|g; s|http://security.debian.org|http://mirrors.aliyun.com|g' /etc/apt/sources.list; \
        fi; \
    fi \
    && apt-get update \
    && apt-get install -y --no-install-recommends \
        build-essential \
        pkg-config \
    && rm -rf /var/lib/apt/lists/*

# Configure Cargo sparse mirror (rsproxy.cn) in both CARGO_HOME (/usr/local/cargo) and /root/.cargo
RUN if [ "${USE_CN_MIRRORS}" = "true" ]; then \
        for cargo_dir in "${CARGO_HOME:-/usr/local/cargo}" /root/.cargo; do \
            mkdir -p "${cargo_dir}"; \
            printf '[source.crates-io]\nreplace-with = "rsproxy-sparse"\n\n[source.rsproxy-sparse]\nregistry = "sparse+https://rsproxy.cn/index/"\n\n[net]\nretry = 5\n' > "${cargo_dir}/config.toml"; \
        done; \
    fi

WORKDIR /build

# 1. Dependency pre-compile cache layer (invalidated ONLY when Cargo.toml or Cargo.lock changes)
COPY Cargo.toml Cargo.lock ./
COPY crates/vault-chunks/Cargo.toml ./crates/vault-chunks/Cargo.toml
COPY crates/vault-core/Cargo.toml ./crates/vault-core/Cargo.toml
COPY crates/scanner-pmx/Cargo.toml ./crates/scanner-pmx/Cargo.toml
COPY src-tauri/Cargo.toml src-tauri/build.rs src-tauri/tauri.conf.json ./src-tauri/

RUN mkdir -p crates/vault-chunks/src crates/vault-core/src crates/scanner-pmx/src src-tauri/src/bin \
    && printf 'pub fn _stub() {}\n' > crates/vault-chunks/src/lib.rs \
    && printf 'pub fn _stub() {}\n' > crates/vault-core/src/lib.rs \
    && printf 'pub fn _stub() {}\n' > crates/scanner-pmx/src/lib.rs \
    && printf 'pub fn _stub() {}\n' > src-tauri/src/lib.rs \
    && printf 'fn main() {}\n' > src-tauri/src/main.rs \
    && printf 'fn main() {}\n' > src-tauri/src/bin/vault-server.rs \
    && cargo build --release --locked \
        --manifest-path src-tauri/Cargo.toml \
        --no-default-features \
        --bin vault-server \
        ${CARGO_BUILD_JOBS:+--jobs "${CARGO_BUILD_JOBS}"} \
    && rm -rf \
        crates/vault-chunks/src \
        crates/vault-core/src \
        crates/scanner-pmx/src \
        src-tauri/src \
        target/release/.fingerprint/vault-chunks-* \
        target/release/.fingerprint/vault-core-* \
        target/release/.fingerprint/scanner-pmx-* \
        target/release/.fingerprint/model-manager-* \
        target/release/vault-server \
        target/release/deps/libvault_chunks* \
        target/release/deps/libvault_core* \
        target/release/deps/libscanner_pmx* \
        target/release/deps/libmodel_manager_lib* \
        target/release/deps/vault_server*

# 2. Copy real workspace sources, refresh timestamps, and build the final headless binary
COPY crates ./crates
COPY src-tauri/src ./src-tauri/src

RUN find crates src-tauri/src -type f -name '*.rs' -exec touch {} + \
    && cargo build --release --locked \
        --manifest-path src-tauri/Cargo.toml \
        --no-default-features \
        --bin vault-server \
        ${CARGO_BUILD_JOBS:+--jobs "${CARGO_BUILD_JOBS}"} \
    && strip /build/target/release/vault-server

# ------------------------------------------------------------------------------
# Stage 3: Minimal ARM64 / Multi-Arch Runtime Image (Debian Bookworm Slim)
# ------------------------------------------------------------------------------
FROM ${DOCKER_REGISTRY}/debian:bookworm-slim AS runtime

ARG DEBIAN_FRONTEND=noninteractive
ARG USE_CN_MIRRORS=true

LABEL org.opencontainers.image.title="3D Character Model Manager (ARM64 NAS Vault)" \
      org.opencontainers.image.description="Headless BLAKE3+Zstd deduplicated 3D model version vault, Web UI, and MCP API for ARM64/AMD64 NAS" \
      org.opencontainers.image.version="0.1.0"

# Install runtime dependencies (HTTP Aliyun mirror avoids CA chicken-and-egg before ca-certificates):
# - ca-certificates: TLS roots for rustls / HTTPS sync
# - curl: container healthcheck
# - python3, python3-pil, python3-zstandard: fast headless .blend thumbnail extraction
# - tzdata: proper TZ=Asia/Shanghai log & timestamp support
RUN if [ "${USE_CN_MIRRORS}" = "true" ]; then \
        if [ -f /etc/apt/sources.list.d/debian.sources ]; then \
            sed -i 's|http://deb.debian.org|http://mirrors.aliyun.com|g; s|http://security.debian.org|http://mirrors.aliyun.com|g' /etc/apt/sources.list.d/debian.sources; \
        fi; \
        if [ -f /etc/apt/sources.list ]; then \
            sed -i 's|http://deb.debian.org|http://mirrors.aliyun.com|g; s|http://security.debian.org|http://mirrors.aliyun.com|g' /etc/apt/sources.list; \
        fi; \
    fi \
    && apt-get update \
    && apt-get install -y --no-install-recommends \
        ca-certificates \
        curl \
        python3 \
        python3-pil \
        python3-zstandard \
        tzdata \
    && rm -rf /var/lib/apt/lists/* \
    && mkdir -p /app /data/vault /data/models

WORKDIR /app

# Copy compiled Rust server, built Web UI, and Python sidecar module
COPY --from=rust-builder /build/target/release/vault-server /usr/local/bin/vault-server
COPY --from=frontend-builder /app/dist /app/dist
COPY python/model_vault_worker /app/python/model_vault_worker
COPY python/pyproject.toml /app/python/pyproject.toml

RUN chmod +x /usr/local/bin/vault-server

# Default environment configuration for ARM64 NAS Docker deployment
ENV TZ="Asia/Shanghai" \
    LANG="C.UTF-8" \
    LC_ALL="C.UTF-8" \
    MALLOC_ARENA_MAX="2" \
    PYTHONIOENCODING="utf-8" \
    PYTHONUTF8="1" \
    PYTHONPATH="/app/python" \
    MODEL_VAULT_HOST="0.0.0.0" \
    MODEL_VAULT_PORT="17420" \
    MODEL_VAULT_VAULT_ROOT="/data/vault" \
    MODEL_VAULT_WORKSPACE_ROOT="/data/models" \
    MODEL_VAULT_STATIC_DIR="/app/dist" \
    MODEL_VAULT_PYTHON_PATH="/usr/bin/python3" \
    MODEL_VAULT_PYTHON_DIR="/app/python" \
    MODEL_VAULT_SQLITE_JOURNAL="WAL" \
    RUST_LOG="info"

# Verify Python sidecar & native ARM64 dependencies import cleanly at image build time
RUN /usr/bin/python3 -c "import PIL, zstandard, model_vault_worker; print('python sidecar ready')"

VOLUME ["/data/vault", "/data/models"]

EXPOSE 17420

HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
    CMD curl -fsS "http://127.0.0.1:${MODEL_VAULT_PORT:-17420}/api/health" || exit 1

ENTRYPOINT ["/usr/local/bin/vault-server"]
