# MMD-Vault

[简体中文](README.md) · [Collaboration](#multi-site-collaboration-and-edge-cache) · [Windows](#windows) · [NAS](#arm64-nas) · [CLI / MCP](python/README.md)

An asset library and multi-device collaboration tool for Blender and MMD. Browse models and stages by thumbnail, organize turnaround sheets and outfit references by character/skin, and store `.blend`, PMX, textures, editor plugins, and AI skills in a BLAKE3 content-addressed (CAS) vault.

![The motion player with a running clip selected and the mannequin paused at frame 30](docs/images/motion.png)

Preview a VMD clip on the mannequin. Pause and click **选择 PMX** to resume from the same frame on your model. The browser handles rendering and optional [60 Hz physics](docs/nas-docker-deploy.md#网页预览在哪里运行) on your device.

## Save and retrieve versions

![Save a snapshot locally or on a NAS, download a separate copy, or load files in the browser for playback](docs/images/workflow.en.svg)

Scanning indexes files in place. Take a snapshot before and after editing, then select both versions under **多选对比** to inspect rigid-body, joint, and texture diffs. Downloading an earlier version produces a separate copy.

- **Source trunks and shadow branches**　Treat Blender / Marvelous Designer (BL/MD) projects as source trunks that automatically link downstream derived branches, while folding PMX export branches into shadow entries to keep the DAG readable.
- **Cross-device 3D preview and viewer**　Generate CAS-backed `.glb` previews from `.blend` assets for browser viewing on devices without Blender. The branch DAG supports fullscreen expansion and reference images support zoom/pan inspection.

<details>
<summary>See a PMX comparison · Stage outfit v1.2 → v1.3</summary>

![The example comparison shows 32 more rigid bodies and two edited textures](docs/images/pmx-diff.png)

</details>

## Modular parts and outfit assembly

![BL/MD source trunk feeds modular part slots with exact_restore or free_compose assembly, auto-syncing derived long-hair and twintail branches with folded PMX export shadows and generating CAS .glb previews from .blend](docs/images/branch-assembly.en.svg)

- **Custom slots with remote sync**　Extend the built-in slots (body, head/face, top, bottom, outfit, shoes, hair, etc.) with custom part slots that sync across devices.
- **Dual assembly modes**　Support `exact_restore` for lossless PMX reconstruction (byte-for-byte verified) and `free_compose` for mix-and-match outfits with incremental skeleton grafting, Foot IK preservation, and physics rigid-body deduplication.

## Production Projects and Version Management (v0.4.0)

Group a local MV, short, or modeling workspace together with its cross-asset manifest in one versioned view. Both files and references are protected from GC and LRU eviction while active (until soft-deleted):

- **Branches, tags, and release milestones**　Create lightweight branches and tags from any revision, switch the active branch (`main` and the active branch are protected from deletion), edit `versionLabel`, `changelog`, and `isRelease` flags, and choose target branch, label, and release status when packing a snapshot.
- **Per-revision reference snapshots and dual-layer diffs**　Every new revision captures a snapshot of its cross-asset references for accurate historical inspection. Comparing any two revisions shows file additions, modifications, removals, size delta, and reference changes (`added` / `modified` / `removed`).
- **Non-destructive rollback and safe pruning**　Rolling back creates a new `r(MAX+1)` revision from the target revision's files (optionally restoring its reference snapshot) without erasing history. Pruning supports explicit revision numbers or keeping the latest N revisions per branch while always protecting `HEAD`, branch heads, tags, and releases and re-parenting surviving DAG children.
- **Extensible cross-asset references and dependency checks**　Link `pmx`, `blend`, `vmd`, `audio`, `stage`, `tool_bundle`, `reference_set`, `external`, or any custom kind (1–64 chars), and audit each reference as `ok`, `outdated`, `not_hydrated`, `missing_metadata`, or `external`.
- **Cancellable `.zst` packed snapshots and safe restore**　Desktop snapshots skip existing blobs incrementally and upload changes in zero-recompress `.zst` passthrough batches (up to 1024 blobs / 48 MiB raw per batch, end-to-end cancellable with zero partial revisions committed). Restores preview add/update/remove diffs first, back up overwritten files under `.mv-project-backup-<timestamp>`, and support optional `exactMirror`.

## Multi-site collaboration and edge cache

![Primary Windows workstation pushes snapshots, PE/Blender tool bundles, and AI skills to the ARM64 NAS Docker hub (BLAKE3+Zstd dedup CAS, SQLite FTS5, and native /mcp URL); remote PCs use Edge mirror placeholder sync, pin folders or models to local cache, align plugins in one click, auto-write .agents/.claude/.codex/.cursor, monitor live transfer rates, and upgrade in place](docs/images/multi-site-collab.en.svg)

- **Multi-device topology**　Run the primary server on an ARM64 NAS via Docker (fits 1 GiB RAM devices), with Windows desktop clients connecting directly or through an Edge mirror cache node.
- **Weak-network and cache controls**　Includes latency/bandwidth speed tests, placeholder commits that sync files incrementally in the background, zero-recompress `.zst` passthrough bundle streaming (`X-Vault-Accept-Zstd-Bundle: 1`, up to 1024 blobs per batch with fail-closed BLAKE3 verification) across model push/pull/hydration, one-click pin-to-local-cache per directory or model, a thumbnail visibility toggle (suppresses thumbnail requests when off), and a header live transfer bar with upload/download speeds and task progress.
- **Local desktop MCP edge-cache acceleration**　Windows desktop clients running Edge mirror expose `http://127.0.0.1:17420/mcp` to serve cached reads locally, fall back to the primary NAS on misses or empty catalog lists, and write through to the primary NAS with anti-loop protection. The workspace Python MCP and `mvault.py` auto-detect this local edge node as well.
- **Default local reference image cache**　Edge mirror enables `syncReferences: true` by default, automatically hydrating all reference sets via `.zst` batches on pull sync and protecting them from LRU eviction. In `NAS 库` mode, the desktop proxy serves already-cached blobs directly from local CAS (`X-Vault-Local-Cache: HIT`, ~1 ms) and write-through caches viewed image blobs (`<= 32 MiB`, BLAKE3-verified) to local CAS.
- **Remote connect and authentication**　Import remote profiles in one click using `mmdvault://connect` URIs. Built-in username/password and API token auth supports persistent cross-origin login sessions, local proxy forwarding, and automatic ephemeral port fallback on the desktop client when the default port is occupied.

## Tool alignment and AI collaboration

- **PmxEditor and Blender plugin alignment**　Auto-detects local PmxEditor (app binary, `_plugin`, `_data`, `PmxAgent`, and config files) and multiple Blender versions (`scripts/addons`, 4.2+/5.x `extensions/user_default`, and optional user config), deduplicating via BLAKE3 CAS and streaming packed archives to and from the NAS. Transfers support end-to-end cancellation and `rN → rN+1` incremental updates; new machines can preview diffs, auto-backup before overwriting, and align in one click.
- **AI skill hub and native URL MCP**　Hosts skills and recorded lessons with SQLite FTS5 search and CAS storage. Exposes a built-in `/mcp` (and `/api/mcp`) Streamable HTTP endpoint (**30 tools**, covering skills, lessons, vault, mirror, tool bundles, and project/version tools `list_projects` / `get_project` / `upsert_project_reference` / `compare_project_revisions` / `manage_project_version`) for external AI clients, featuring 1–5 star quality ratings (`ai`/`human`, `needsIteration` tracking), a compact recently-updated skills feed (`GET /api/v2/skills/updates` and `list_skill_updates`), and safe AI skill iteration (`iterate_skill` with optimistic concurrency and companion-file preservation). The desktop client syncs skills into `.agents/skills`, `.claude/skills`, `.codex/skills`, and `.cursor/skills`.

## Windows

### Download prebuilt installers (recommended)

Download Windows x64 builds from GitHub Releases [`desktop-latest`](https://github.com/AiMiDi/MMD-Vault/releases/tag/desktop-latest) (NSIS installer, MSI, and portable ZIP with `SHA256SUMS.txt` and `release-meta.json`), or from the **下载客户端** button in the top-right corner of the NAS web UI.

The desktop client includes built-in one-click in-place self-upgrade for both NSIS (invoked passively with `/P /UPDATE`, writing diagnostics to `last-update.log`) and portable installs: it fetches `release-meta.json` directly from GitHub's static CDN (avoiding API rate limits) and enforces SHA-256 verification before installing.

### Build from source

Install Node.js 22, Rust 1.90+ and the Visual Studio Desktop development with C++ workload. In PowerShell at the repository root, replace the example paths with your project folder and a separate vault directory.

```powershell
npm ci
.\src-tauri\launch-desktop.ps1 -Rebuild -WorkspaceRoot D:\MMD -VaultRoot D:\Vault
```

## ARM64 NAS

Copy [docker-compose.ghcr.yml](docker-compose.ghcr.yml) to a project directory on the NAS and run these commands there.

```sh
export MODEL_VAULT_IMAGE=ghcr.io/aimidi/mmd-vault:latest
docker compose -f docker-compose.ghcr.yml up -d
```

Open `http://<NAS-IP>:17420` on your LAN. Direct LAN access bypasses login by default, while reverse-proxied or public access requires authentication. Before exposing the server publicly, set an admin password and API token from the top-right security button (or via environment variables). See [volumes, authentication and updates (中文)](docs/nas-docker-deploy.md#2-用-compose-部署和更新).

[Build and test](docs/development.md) · [MIT](Cargo.toml)
