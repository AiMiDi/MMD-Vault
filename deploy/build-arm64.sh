#!/usr/bin/env bash
# ==============================================================================
# build-arm64.sh — Build & export Model Manager Docker image for ARM64 NAS
#
# Works on:
#   - ARM64 NAS Linux directly (native build, zero QEMU overhead)
#   - x86_64 Linux / macOS (cross-build via Docker Buildx + QEMU binfmt)
#
# Examples:
#   ./deploy/build-arm64.sh
#   ./deploy/build-arm64.sh --keep-tar
#   ./deploy/build-arm64.sh --image ghcr.io/user/model-vault-nas --tag v0.1.0 --platform linux/arm64,linux/amd64 --push
# ==============================================================================
set -euo pipefail

IMAGE_NAME="model-vault-nas"
TAG="latest"
PLATFORM="linux/arm64"
OUTPUT_DIR=""
BUILDER_NAME="model-vault-builder"
PUSH=0
NO_EXPORT=0
KEEP_TAR=0
NO_CACHE=0

usage() {
  cat <<'EOF'
Usage: ./deploy/build-arm64.sh [OPTIONS]

Options:
  --image <name>        Image repository/name (default: model-vault-nas)
  --tag <tag>           Image tag (default: latest)
  --platform <plat>     Target platform(s) (default: linux/arm64)
  --output-dir <dir>    Directory for exported .tar.gz (default: deploy/out)
  --builder <name>      Docker Buildx builder name (default: model-vault-builder)
  --push                Push image to registry (required for multi-platform)
  --no-export           Build & load locally without exporting .tar.gz
  --keep-tar            Keep uncompressed .tar alongside .tar.gz
  --no-cache            Pass --no-cache to docker buildx build
  -h, --help            Show this help message
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --image)      IMAGE_NAME="${2:?Missing value for --image}"; shift 2 ;;
    --tag)        TAG="${2:?Missing value for --tag}"; shift 2 ;;
    --platform)   PLATFORM="${2:?Missing value for --platform}"; shift 2 ;;
    --output-dir) OUTPUT_DIR="${2:?Missing value for --output-dir}"; shift 2 ;;
    --builder)    BUILDER_NAME="${2:?Missing value for --builder}"; shift 2 ;;
    --push)       PUSH=1; shift ;;
    --no-export)  NO_EXPORT=1; shift ;;
    --keep-tar)   KEEP_TAR=1; shift ;;
    --no-cache)   NO_CACHE=1; shift ;;
    -h|--help)    usage; exit 0 ;;
    *)
      echo "ERROR: Unknown option: $1" >&2
      usage >&2
      exit 1
      ;;
  esac
done

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"
DOCKERFILE_PATH="${REPO_ROOT}/Dockerfile"
OUTPUT_DIR="${OUTPUT_DIR:-${SCRIPT_DIR}/out}"
FULL_IMAGE="${IMAGE_NAME}:${TAG}"

if [[ ! -f "${DOCKERFILE_PATH}" ]]; then
  echo "ERROR: Dockerfile not found at ${DOCKERFILE_PATH}" >&2
  exit 1
fi

if [[ "${PLATFORM}" == *,* && "${PUSH}" -ne 1 ]]; then
  echo "ERROR: Multi-platform build ('${PLATFORM}') requires --push because local 'docker load/save' supports a single platform." >&2
  echo "       For offline NAS .tar.gz export, use: --platform linux/arm64" >&2
  exit 1
fi

if ! command -v docker >/dev/null 2>&1; then
  echo "ERROR: 'docker' CLI not found in PATH." >&2
  exit 1
fi

if ! docker info >/dev/null 2>&1; then
  echo "ERROR: Docker daemon is not running or current user lacks permission." >&2
  exit 1
fi

HOST_ARCH="$(uname -m)"
echo "==> Host architecture: ${HOST_ARCH} | Target platform: ${PLATFORM}"

BUILD_ARGS=()
if [[ "${NO_CACHE}" -eq 1 ]]; then
  BUILD_ARGS+=("--no-cache")
fi

# Native ARM64 single-platform build can use standard buildx default driver or docker-container
if docker buildx version >/dev/null 2>&1; then
  USE_NATIVE=0
  if [[ ("${HOST_ARCH}" == "aarch64" || "${HOST_ARCH}" == "arm64") && "${PLATFORM}" == "linux/arm64" && "${PUSH}" -ne 1 ]]; then
    USE_NATIVE=1
  fi

  if [[ "${USE_NATIVE}" -eq 1 ]]; then
    echo "==> Native ARM64 host detected — building directly with local Docker engine"
    docker buildx build \
      --platform "${PLATFORM}" \
      --tag "${FULL_IMAGE}" \
      --file "${DOCKERFILE_PATH}" \
      --load \
      "${BUILD_ARGS[@]}" \
      "${REPO_ROOT}"
  else
    echo "==> Ensuring Buildx builder '${BUILDER_NAME}' is ready"
    if docker buildx inspect "${BUILDER_NAME}" >/dev/null 2>&1; then
      docker buildx use "${BUILDER_NAME}"
    else
      docker buildx create --name "${BUILDER_NAME}" --driver docker-container --use
    fi

    INSPECT_OUT="$(docker buildx inspect --bootstrap)"
    echo "${INSPECT_OUT}"

    if [[ "${PLATFORM}" == *"linux/arm64"* ]] && ! grep -q "linux/arm64" <<<"${INSPECT_OUT}"; then
      echo "" >&2
      echo "WARNING: Buildx builder does not report linux/arm64 emulation support." >&2
      echo "         On x86_64 Linux, install QEMU binfmt once with:" >&2
      echo "           docker run --privileged --rm tonistiigi/binfmt --install arm64" >&2
      echo "" >&2
    fi

    if [[ "${PUSH}" -eq 1 ]]; then
      OUTPUT_FLAG="--push"
    else
      OUTPUT_FLAG="--load"
    fi

    echo "==> Building image '${FULL_IMAGE}' for '${PLATFORM}'"
    docker buildx build \
      --platform "${PLATFORM}" \
      --tag "${FULL_IMAGE}" \
      --file "${DOCKERFILE_PATH}" \
      "${OUTPUT_FLAG}" \
      "${BUILD_ARGS[@]}" \
      "${REPO_ROOT}"
  fi
else
  if [[ "${PUSH}" -eq 1 || "${PLATFORM}" == *,* ]]; then
    echo "ERROR: 'docker buildx' is required for multi-platform builds or --push." >&2
    exit 1
  fi
  echo "==> 'docker buildx' not found; falling back to 'docker build' (requires native host arch)"
  DOCKER_BUILDKIT=1 docker build \
    --platform "${PLATFORM}" \
    --tag "${FULL_IMAGE}" \
    --file "${DOCKERFILE_PATH}" \
    "${BUILD_ARGS[@]}" \
    "${REPO_ROOT}"
fi

if [[ "${PUSH}" -eq 1 ]]; then
  echo ""
  echo "[OK] Image pushed successfully: ${FULL_IMAGE} (${PLATFORM})"
  exit 0
fi

if [[ "${NO_EXPORT}" -eq 1 ]]; then
  echo ""
  echo "[OK] Image built and loaded locally: ${FULL_IMAGE} (${PLATFORM})"
  exit 0
fi

echo "==> Exporting portable image archive via 'docker save'"
mkdir -p "${OUTPUT_DIR}"

SAFE_NAME="$(printf '%s' "${IMAGE_NAME}" | tr -c '[:alnum:]._-' '_')"
SAFE_TAG="$(printf '%s' "${TAG}" | tr -c '[:alnum:]._-' '_')"
SAFE_PLAT="$(printf '%s' "${PLATFORM}" | tr -c '[:alnum:]._-' '-')"
BASE_NAME="${SAFE_NAME}-${SAFE_TAG}-${SAFE_PLAT}"
TAR_PATH="${OUTPUT_DIR}/${BASE_NAME}.tar"
TAR_GZ_PATH="${OUTPUT_DIR}/${BASE_NAME}.tar.gz"

rm -f "${TAR_PATH}" "${TAR_GZ_PATH}" "${TAR_GZ_PATH}.sha256"

docker save -o "${TAR_PATH}" "${FULL_IMAGE}"
gzip -c "${TAR_PATH}" > "${TAR_GZ_PATH}"

if [[ "${KEEP_TAR}" -ne 1 ]]; then
  rm -f "${TAR_PATH}"
fi

if command -v sha256sum >/dev/null 2>&1; then
  SHA256="$(sha256sum "${TAR_GZ_PATH}" | awk '{print $1}')"
elif command -v shasum >/dev/null 2>&1; then
  SHA256="$(shasum -a 256 "${TAR_GZ_PATH}" | awk '{print $1}')"
else
  SHA256="(unavailable)"
fi

if [[ "${SHA256}" != "(unavailable)" ]]; then
  printf '%s  %s\n' "${SHA256}" "$(basename "${TAR_GZ_PATH}")" > "${TAR_GZ_PATH}.sha256"
fi

SIZE_HR="$(du -h "${TAR_GZ_PATH}" | awk '{print $1}')"

cat <<EOF

======================================================================
 ARM64 NAS Docker image exported successfully!
======================================================================
 Image Tag : ${FULL_IMAGE}
 Platform  : ${PLATFORM}
 Archive   : ${TAR_GZ_PATH} (${SIZE_HR})
 SHA-256   : ${SHA256}

 Next steps on your ARM64 NAS:
   1. Copy $(basename "${TAR_GZ_PATH}") and docker-compose.yml to your NAS.
   2. Import in NAS Docker UI, OR via SSH:
        docker load -i $(basename "${TAR_GZ_PATH}")
        docker compose up -d --no-build
EOF
