<div align="center">

# MMD-Vault

**3D Character Asset Vault, Git-Style Version Manager & ARM64 NAS Workbench for Blender + PMX / MMD Workflows**

[**English**](README.en.md) · [**简体中文**](README.md)

[![ARM64 Docker CI](https://github.com/AiMiDi/MMD-Vault/actions/workflows/docker-arm64.yml/badge.svg)](https://github.com/AiMiDi/MMD-Vault/actions/workflows/docker-arm64.yml)
[![GHCR ARM64](https://img.shields.io/badge/GHCR-linux%2Farm64-2496ED?logo=docker&logoColor=white)](https://github.com/AiMiDi/MMD-Vault/pkgs/container/mmd-vault)
[![Rust 1.90+](https://img.shields.io/badge/Rust-1.90%2B-F74C00?logo=rust&logoColor=white)](Cargo.toml)
[![React 19 + Tauri v2](https://img.shields.io/badge/UI-React%2019%20%2B%20Tauri%20v2-38BDF8?logo=react&logoColor=white)](package.json)
[![MCP 31 Tools](https://img.shields.io/badge/MCP-31%20Tools%20%28Multimodal%29-7C3AED)](python/README.md)
[![License: MIT](https://img.shields.io/badge/License-MIT-22C55E)](Cargo.toml)

</div>

---

**MMD-Vault** is a local-first + ARM64 NAS-backed asset and version management platform built specifically for personal 3D character, Blender, and MikuMikuDance (PMX / VMD / VPD / WAV) pipelines. It brings together an **Eagle-style cover-first visual gallery**, **Git-grade explicit branches, merges, and offline downloads**, a **Perforce-style personal workspace**, **BLAKE3 + Zstd + M3 chunk-level global deduplication**, **browser-only 3D & motion previews**, and a **31-tool multimodal AI MCP server** in one lightweight architecture:

- **Fast Local SSD Editing + ARM64 NAS Long-Term Deduplicated Archive**: Keep editing `.blend`, `.pmx`, `.zprj`, and textures at full speed on your local Windows SSD with Blender / PmxEditor / Marvelous Designer, while syncing deduplicated snapshots to an always-on ARM64 NAS (tested on 4 GB RAM RK3568 / Synology / QNAP / fnOS / ZSpace hosts) using PC-side chunking, Zstd pre-compression, and 4-way concurrent uploads.
- **Strictly Non-Destructive Read-Only Scanning**: Never moves, renames, or mutates your original project folders, texture paths, naming conventions, or Blender SavePoints histories.

---

## Architecture

```text
┌──────────────────────────────────────────────────────────┐       HTTPS / LAN HTTP (Port 17420)        ┌────────────────────────────────────────────────────────────┐
│  Windows Desktop Client (mmd-vault-manager.exe · Tauri)  │   M3 Chunks + PC Zstd + 4-Way Concurrent   │  ARM64 NAS Docker (vault-server · linux/arm64)           │
│  • 1-click Local Vault ↔ Remote NAS data source switch   │ ─────────────────────────────────────────▶ │  • Headless Rust Axum API + Embedded React 19 Web UI       │
│  • P4-style Personal Workspace (fetch/submit/shelf/free) │ ◀───────────────────────────────────────── │  • Hot SQLite (WAL) index + Cold BLAKE3/Zstd/M3 Chunk CAS  │
│  • Native launch for Blender / PmxEditor / MD + SavePts  │     Offline Range 206 / ZIP64 Downloads    │  • Zero GTK/WebKit/OpenSSL deps; ~512 MB RAM budget        │
│  • Optional crash-isolated C++ libMMD (mmd-analyzer.exe) │                                            │  • clientPreviewOnly=true: zero preview compute on NAS     │
└──────────────────────────────────────────────────────────┘                                            └─────────────────────────────┬──────────────────────────────┘
                                                                                                                                      │ HTTP + optional X-Vault-Token
                                                                                                        ┌─────────────────────────────▼──────────────────────────────┐
                                                                                                        │  Any Browser & AI Agent MCP Clients                        │
                                                                                                        │  • WebWorker + WebGL 2: PMX, motion and physics            │
                                                                                                        │  • 31-Tool Multimodal MCP (on-demand reference reading)    │
                                                                                                        └────────────────────────────────────────────────────────────┘
```

---

## Key Capabilities

### 1. Cover-First Asset Gallery & Multi-View Studio
- **Seven Dedicated Workspace Views**: Top-level navigation separates **`Library`** (with **`Models / Stages / All`** scope tabs), **`References`**, **`Parts Wardrobe`**, **`Motion & Audio`**, **`Outfit Builder`**, **`Workspace`**, and **`Storage Stats`**.
- **Cover-First Browsing & Custom Nested Groups**: Cards lead with crisp cover art and quick filters (`PMX`, `Blend`, `Releases`, `Needs Cover`, `SavePoints`); unlimited nested custom groups, custom asset types, and batch assignment (deleting a group never deletes any asset or version).
- **Dual-Cover Switcher & Reference Image Library**: Upload and toggle **two cover slots (`slot=0 / slot=1`)** per model/stage; manage character turnarounds, concept art, and outfit/hair/prop reference sheets in a dedicated **Reference Gallery** featuring a lightbox with **zoom, horizontal mirror flip, dual-sheet side-by-side comparison, and filmstrip navigation**.

### 2. Browser Previews (Web Workers, WebGL 2 and WebAssembly)
- **Interactive PMX 3D Preview & Diff**: Parses PMX 2.0/2.1 geometry, skeleton, rigid bodies, and materials directly inside a browser Web Worker (up to 256 MiB per PMX) and renders via WebGL 2 (Three.js) with consistent LH→RH front-facing orientation, **`MMD Toon` (albedo / toon ramp / SPA / SPH / outlines)**, **`Standard Textured`**, and **`Clay`** shading modes, fullscreen + collapsible material sidebar, bone/rigid-body overlays, and topology-checked dual-viewport vertex/weight diff heatmaps.
- **VMD motions and VPD poses**　Select a clip (up to 64 MiB) to preview the main bones and approximate foot IK on a wooden mannequin. Choose a PMX from the library or open a local folder with its textures. Pause to compare models at the same frame. Step through frames, adjust speed, rotate, zoom or expand the view.
- **PMX physics**　For models with dynamic rigid bodies, enable or reset physics in the player. The browser loads babylon-mmd on demand and runs Bullet locally using the model's rigid bodies and joints. The NAS serves library files. Bone animation, morphs, physics and rendering run on the client. Simulation results may differ from native MMD.
- **On-Demand WAV Waveforms & Audio Pairing**: Decodes WAV waveforms locally in the browser (up to 256 MiB), recommends VMD↔WAV pairings with BLAKE3 identity disambiguation, and saves multi-track integer microsecond offsets (`offsetUs`).

### 3. Git-Grade Versioning, Explicit Branches & Personal Workspace
- **Multi-Parent DAG & Strict Action Boundaries**: Create **0-byte** explicit branches or protected tags (`branch` / `tag`) from any historical commit, run LCA 3-way merge previews with explicit per-file conflict resolution, enforce optimistic concurrency (`expectedHeadId` / `409 HEAD_MOVED`), and guarantee idempotent commits.
- **Four Strictly Separated Actions**: Browsing history is read-only and never touches disk; downloading outputs immutable copies (supporting HTTP `Range 206` resume and UTF-8 `ZIP64` even when the source folder is offline); restoring defaults to a new empty directory (in-place overwrite mandates a verified `safety-backup` snapshot first); releasing pins immutable versions.
- **Structured PMX Diff & SavePoints Import**: Pure-Rust PMX 2.0/2.1 parser computes exact deltas across vertices, materials, bones, rigid bodies, joints, weights, and textures, and imports Blender SavePoints snapshot histories.
- **Perforce-Style Personal Workspace**: Supports managed SSD working copies, partial baseline-synthesized commits, CAS-backed shelves (protected from GC), offline topologically ordered outbox sync, and hash-verified local space release.

### 4. BLAKE3 + Zstd + M3/M3G Global Deduplicated Storage
- **Format-Aware Chunking**: Splits Zstd-compressed `.blend` files along exact RFC 8878 frame boundaries without recompression; applies deterministic Gear-Hash FastCDC + Zstd to uncompressed `.blend` / `.pmx` / `.psd`; stores already-compressed `.png` / `.jpg` / `.zip` raw; supports format-aware `.vmd` segmentation.
- **Cross-Character Reuse & Hot/Cold Tiering**: Shares identical files and chunks globally across characters, skins, branches, motions, and audio; pairs smoothly with SSD hot SQLite/cache + HDD cold object storage; PC-side chunking & Zstd pre-compression (`X-Vault-Codec: zstd`) offloads compression CPU from low-power ARM64 NAS hardware.

### 5. Parts Wardrobe, Motion/Audio Sync & Verified Outfit Assembly (L1 → L2 → L3)
- **Parts Wardrobe (M4 / M7)**: Read-only PMX and Blender (`--factory-startup --disable-autoexec`) part indexing that excludes physics rigid-body/joint helpers while preserving human curation across rescans; promotes indexed L1 parts into standalone L2 reusable Part Assets.
- **Outfit Combiner & Verified Assembly (M7 / M8 / M9)**: Locks slot versions (`body / hair / top / bottom / outfit / shoes / accessory`), computes 4D compatibility checks (rig, texture collisions, geometry, motion), exports drift-free L2 source bundles, and builds L3 assembled `.pmx` (lossless pure-Rust codec + optional independent `mmd-analyzer` check) and `.blend` (two-pass Blender reopen verification) outputs.

### 6. 31-Tool Multimodal AI MCP Server
- Zero-dependency JSON-RPC 2.0 stdio MCP server (`python -m model_vault_worker.mcp_server`) exposing **31 tools** covering library inspection, snapshotting, PMX structural diffing, branching/downloads, personal workspaces, dedup stats, PMX/VMD compatibility, parts wardrobe, outfit assembly, custom categories, and the Reference Image Library.
- **KV-Cache-Friendly Two-Step Multimodal Image Reading**: Agents first call lightweight `list_references` (metadata & `fileId` only, zero inline base64), then fetch individual sheets on demand via `get_reference_image` returning a native MCP `{"type": "image", "data": "...", "mimeType": "..."}` content block—deterministically stripping EXIF metadata and compositing transparent PNG lineart onto `#ffffff` so repeated calls yield byte-identical base64 for LLM prompt/KV-cache stability.

### 7. Optional Native C++ `libMMD` Rust FFI Bridge
- Standalone crate `crates/libmmd-bridge` optionally links C++ `libMMD` under `--features native-libmmd` to build a crash-isolated `mmd-analyzer.exe` (zero Python DLL dependencies) for PMX/VMD/PMD/VPD cross-checking and L3 assembly verification.
- Default builds and ARM64 NAS Docker builds exclude `crates/libmmd-bridge/` completely (enforced in `.dockerignore`), keeping NAS and CI builds 100% pure Rust with zero C++ toolchain requirements.

---

## Quick Start

### Option 1: Zero-Compile ARM64 NAS Docker Deployment (Recommended)

GitHub Actions builds and publishes native `linux/arm64` images on `ubuntu-24.04-arm` runners straight to GHCR so your NAS updates in ~10 seconds with zero local compilation:

- **GitHub Container Registry**: `ghcr.io/aimidi/mmd-vault:latest`
- **Mainland China Mirror (anonymous pull)**: `ghcr.nju.edu.cn/aimidi/mmd-vault:latest`

Deploy using the pull-only [docker-compose.ghcr.yml](docker-compose.ghcr.yml):

```bash
mkdir -p data/vault data/models

# Pull and start (switch to ghcr.nju.edu.cn/aimidi/mmd-vault:latest in Mainland China)
export MODEL_VAULT_IMAGE=ghcr.io/aimidi/mmd-vault:latest
docker compose -f docker-compose.ghcr.yml pull
docker compose -f docker-compose.ghcr.yml up -d

# Verify health and v2 capabilities
curl -s http://127.0.0.1:17420/api/health
curl -s http://127.0.0.1:17420/api/v2/capabilities
```

Open `http://<nas-ip>:17420` in any browser. For Synology / QNAP / fnOS / ZSpace setup, low-RAM self-building ([Dockerfile.nas-fast](Dockerfile.nas-fast)), offline `.tar.gz` Buildx export ([deploy/build-arm64.ps1](deploy/build-arm64.ps1) / [deploy/build-arm64.sh](deploy/build-arm64.sh)), and token security, see [docs/nas-docker-deploy.md](docs/nas-docker-deploy.md).

### Option 2: Standalone Windows Desktop Client (`mmd-vault-manager.exe`)

Embeds the built Web UI directly into a single native Tauri v2 executable with 1-click Blender / PmxEditor / Marvelous Designer launch and a header **`Local ↔ NAS`** data-source toggle:

```powershell
# 1. Build frontend bundle
npm ci
npm run build

# 2. Build standalone desktop executable with embedded dist/
cargo build --release --manifest-path src-tauri/Cargo.toml --features custom-protocol --bin mmd-vault-manager

# 3. Launch (or pass -NasUrl via src-tauri/launch-desktop.ps1)
.\src-tauri\launch-desktop.ps1 -NasUrl "http://192.168.1.100:17420"
```

For high-throughput batch ingestion from local PC storage to your NAS (local M3 chunking + Zstd pre-compression + 4-way concurrent push), build the standalone CLI importer `vault-importer`:

```powershell
cargo build --release --manifest-path src-tauri/Cargo.toml --no-default-features --bin vault-importer
```

### Option 3: AI / MCP Client Integration (31 Tools)

Add the stdio MCP server to Antigravity, Claude Desktop, or Cursor (zero mandatory third-party Python deps; optional `Pillow` + `zstandard` enable image resizing and `.blend` thumbnail extraction):

```json
{
  "mcpServers": {
    "model-vault": {
      "command": "python",
      "args": ["-m", "model_vault_worker.mcp_server"],
      "env": {
        "PYTHONPATH": "/path/to/MMD-Vault/python",
        "MODEL_VAULT_API_URL": "http://<nas-ip>:17420",
        "MODEL_VAULT_API_TOKEN": ""
      }
    }
  }
}
```

> Point `MODEL_VAULT_API_URL` to `http://127.0.0.1:17420` when targeting a local desktop client or local `vault-server`; leave `MODEL_VAULT_API_TOKEN` empty if authentication is disabled. See [python/README.md](python/README.md) for all 31 MCP tools and CLI flags.

---

## Key Environment Variables

| Variable | Docker Default | Description |
| --- | --- | --- |
| `MODEL_VAULT_HOST` | `0.0.0.0` | HTTP bind host (`127.0.0.1` by default on local desktop) |
| `MODEL_VAULT_PORT` | `17420` | Unified port for Web UI, REST API, NAS sync, and MCP |
| `MODEL_VAULT_VAULT_ROOT` | `/data/vault` | Persistent root for SQLite DB, BLAKE3/Zstd CAS, chunks, and caches |
| `MODEL_VAULT_WORKSPACE_ROOT` | `/data/models` | Optional read-only source models mount |
| `MODEL_VAULT_STATIC_DIR` | `/app/dist` | Embedded React frontend bundle directory |
| `MODEL_VAULT_SQLITE_JOURNAL` | `WAL` | SQLite journal mode (`WAL` on local disks; `DELETE` for SMB/NFS mounts) |
| `MODEL_VAULT_API_TOKEN` | *(empty)* | Optional bearer / `X-Vault-Token` secret protecting `/api/*` (except `/api/health` & `/api/v2/capabilities`) |
| `MODEL_VAULT_PYTHON_PATH` | `/usr/bin/python3` | Python interpreter path |
| `MODEL_VAULT_PYTHON_DIR` | `/app/python` | `model_vault_worker` module directory |
| `TZ` | `Asia/Shanghai` | Container timezone |

---

## Building from Source & Verification

**Prerequisites**: Rust `1.90+`, Node.js `22+`, Python `3.10+` (optional `Pillow`, `zstandard`, `pytest`).

```bash
# Rust workspace tests & headless ARM64 server check (zero GUI dependencies)
cargo test --workspace
cargo test -p model-manager --no-default-features
cargo check -p model-manager --no-default-features --bin vault-server

# Frontend typecheck, Vitest unit tests, and production bundle
npm ci
npm run typecheck
npm test
npm run build

# Python sidecar & 31-tool MCP test suite
cd python && python -m pytest -v

# Optional: standalone crates/libmmd-bridge tests (pure-Rust stub by default; no C++ required)
cargo test --manifest-path crates/libmmd-bridge/Cargo.toml
```

---

## Repository Structure

```text
MMD-Vault/
├── Cargo.toml                        # Rust workspace (vault-chunks, vault-core, scanner-pmx, src-tauri)
├── crates/
│   ├── vault-chunks/                 # M3/M3G classifier, Gear-Hash FastCDC, RFC 8878 Zstd frames, VMD chunker & bench CLI
│   ├── vault-core/                   # SQLite migrations, BLAKE3+Zstd CAS, M1/M2 DAG, M2W workspaces, root-tracing GC
│   ├── scanner-pmx/                  # Pure-Rust lossless PMX 2.0/2.1 codec/diff/parts/L2 extract/L3 assemble, VMD/VPD & WAV
│   └── libmmd-bridge/                # Optional standalone C++ libMMD Rust FFI + mmd-analyzer (excluded from NAS Docker)
├── src-tauri/                        # Tauri v2 desktop app (mmd-vault-manager), headless vault-server & vault-importer
├── src/                              # React 19 + TypeScript + Tailwind v4 + Three.js UI & browser WebWorker previews
├── python/                           # Zero-dependency 31-tool multimodal MCP server, .blend thumbnails & Blender M4–M8 worker
├── Dockerfile                        # 3-stage multi-arch Dockerfile with Cargo dependency pre-compile cache layer
├── Dockerfile.nas-fast               # 2-stage low-RAM fast Dockerfile reusing prebuilt dist/ (skips Node)
├── docker-compose.ghcr.yml           # Pull-only zero-compile ARM64 NAS Compose file (recommended)
├── docker-compose.yml                # Source-build ARM64 NAS Compose file
├── deploy/                           # Buildx ARM64 cross-build & offline .tar.gz export helpers (.ps1 / .sh)
├── docs/nas-docker-deploy.md         # Detailed ARM64 NAS deployment, sync, and MCP guide (Simplified Chinese)
└── .github/workflows/docker-arm64.yml# Native ubuntu-24.04-arm GitHub Actions pipeline pushing to GHCR & optional Aliyun ACR
```

---

## License

Licensed under the **MIT License** — see [Cargo.toml](Cargo.toml).
