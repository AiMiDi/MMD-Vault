# `model-vault-worker` (Python Sidecar, Thumbnail Pipeline & MCP Server)

Python sidecar package for the local **3D Character Model Version Manager** (`f:\blender\model-manager`).

- **Strictly read-only** on all `.blend`, `.pmx`, and texture files in your workspace.
- Thumbnails are written **only** to the explicit `--out` path passed by the caller.
- Zero mandatory third-party dependencies (uses `Pillow` and `zstandard` when installed, with pure-Python fallbacks for PNG writing and image metadata).

---

## Installation (Editable / Local)

```powershell
cd f:\blender\model-manager\python
pip install -e ".[full]"
```

Or run directly without installing by setting `PYTHONPATH=f:\blender\model-manager\python`.

---

## CLI Usage (`python -m model_vault_worker`)

All commands emit UTF-8 camelCase JSON to `stdout`.

### 1. Health Check

```powershell
python -m model_vault_worker health
```

Example output:
```json
{
  "ok": true,
  "workerVersion": "0.1.0",
  "pythonVersion": "3.13.2",
  "pythonExecutable": "python",
  "pillowAvailable": true,
  "pillowVersion": "12.1.0",
  "zstandardAvailable": true,
  "zstandardVersion": "0.23.0",
  "mcpSdkAvailable": false,
  "blenderAvailable": true,
  "blenderPath": "E:\\Program Files\\Blender Foundation\\Blender 5.3\\blender.exe",
  "blenderVersion": "Blender 5.3.1"
}
```

### 2. Smart Thumbnail Pipeline (`thumb`)

```powershell
python -m model_vault_worker thumb `
  --work-dir "F:\blender\安克雷奇_正式版1" `
  --out "F:\vault\cache\thumbnails\anchorage.png" `
  --mode auto `
  --width 512 `
  --height 512
```

Options:
- `--work-dir <dir>`: Variant folder to inspect.
- `--out <png>`: Destination PNG path (created along with parent folders).
- `--blend <path>`: Optional explicit `.blend` file path.
- `--blender-exe <path>`: Optional explicit `blender.exe` path (also respects `MODEL_VAULT_BLENDER_PATH` / `BLENDER_EXE`).
- `--mode auto|fast|blender`:
  - `auto` (default): (a) existing non-UV preview image (`preview.png`, `render*.png`, etc.) → (b) fast `.blend` embedded `TEST` block extraction (supports raw, gzip, and zstd `.blend`, millisecond latency, no Blender launch) → (c) Blender background studio render (`blender -b --factory-startup`) → (d) `{ "ok": true, "source": "none", ... }`.
  - `fast`: only (a) existing preview and (b) `.blend` embedded thumbnail; never launches Blender.
  - `blender`: forces a fresh front-3/4 Blender background studio render without saving or mutating the `.blend` file.
- `--fit contain|cover|native`: Resize strategy (default: `contain`).
- `--engine auto|workbench|eevee`: Render engine for Blender background renders (default: `auto` → `BLENDER_WORKBENCH` with Studio lighting & texture shading).

Output JSON contract:
```json
{
  "ok": true,
  "source": "blend_embedded",
  "sourcePath": "F:\\blender\\...\\model.blend",
  "outputPath": "F:\\vault\\cache\\thumbnails\\anchorage.png",
  "width": 512,
  "height": 512
}
```
(`source` is one of `"existing_preview" | "blend_embedded" | "blender_render" | "none"`.)

### 3. Texture / Image Inspection (`texture-info`)

```powershell
python -m model_vault_worker texture-info --path "F:\blender\...\tex\face.png"
```

Output JSON:
```json
{
  "ok": true,
  "path": "F:\\blender\\...\\tex\\face.png",
  "width": 2048,
  "height": 2048,
  "format": "PNG",
  "mode": "RGBA",
  "fileSize": 1842310
}
```

### 4. Blender M4–M8 Read-Only Worker Commands (`--factory-startup --disable-autoexec`)

All Blender background operations run with `--factory-startup --disable-autoexec` and **never** overwrite or mutate any source `.blend` file.

```powershell
# M4: Read-only .blend part & dependency indexer (excludes MMD rigidbody/joint proxies)
python -m model_vault_worker index-blend --blend "F:\blender\...\model.blend"

# M6: Display-only GLB exporter for Three.js preview (hides physics proxies)
python -m model_vault_worker export-glb --blend "F:\blender\...\model.blend" --out "C:\temp\preview.glb"

# M7: L2 standalone part extraction + independent Pass-2 re-open verification
python -m model_vault_worker extract-blend-part `
  --blend "F:\blender\...\outfit.blend" `
  --objects "AC_T_01_偏肩长上衣" `
  --out "C:\temp\part_shirt.blend"

# M8: L3 outfit assembly + independent Pass-2 re-open & pose sanity verification
python -m model_vault_worker assemble-blend `
  --base "F:\blender\...\body.blend" `
  --part "C:\temp\part_shirt.blend" `
  --out "C:\temp\assembled.blend"
```

---

## MCP Server Configuration (`mcp_server.py`)

Exposes a zero-dependency JSON-RPC 2.0 MCP stdio server (**38 tools**) bridging AI agents to the Model Manager HTTP API (`http://127.0.0.1:17420`).

### Exposed MCP Tools
| Tool | Backend Endpoint | Purpose |
| --- | --- | --- |
| `list_models` | `GET /api/library` | List characters, skins, variants, and dedup stats |
| `scan_workspace` | `POST /api/scan` | Trigger read-only workspace scan |
| `get_variant_versions` | `GET /api/variants/:id` | Inspect variant version timeline & files |
| `create_version_snapshot` | `POST /api/variants/:id/versions` | Create CAS snapshot, changelog, and release flag |
| `compare_model_versions` | `POST /api/versions/compare` | Structured PMX diff & BLAKE3 file diff |
| `generate_preview_thumbnail` | `POST /api/thumbnails/generate` | Generate or refresh preview thumbnails |
| `export_release_package` | `POST /api/versions/:id/export` | Export PMX + textures + README (folder or ZIP) |
| `organize_variant` | `PATCH /api/variants/:id` | Rename, re-tag, or move a variant across characters/skins |
| `update_variant_thumbnail` | `PUT /api/variants/:id/thumbnail` | Upload a local PNG/JPEG/WebP file as a variant's cover thumbnail |
| `prune_empty_variants` | `POST /api/variants/prune-empty` | Remove 0-version variants and resulting empty skins/characters |
| `get_asset_graph` | `GET /api/v2/assets/:id/graph` | Retrieve v2 refs (branches/tags) and multi-parent commit DAG |
| `create_branch_or_tag` | `POST /api/v2/assets/:id/refs` | Create a 0-byte branch or tag pointer from any historical commit |
| `plan_version_download` | `POST /api/v2/downloads/plan` | Preview frozen download files, sizes, missing deps, and path collisions |
| `download_version_package` | `POST /api/v2/downloads` + `GET /api/v2/downloads/:id/content` | Stream immutable ZIP64/raw package to local `--out` and verify bytes & BLAKE3 |
| `get_workspace_status` | `GET /api/v2/workspaces/:id/status` | Inspect P4-style local working copies, pending changes, and outbox queue |
| `submit_workspace_changes` | `POST /api/v2/workspaces/:id/submit` | Synthesize partial or full commit from baseline and push via outbox |
| `get_storage_stats` | `GET /api/v2/storage/stats` | Report M3/M3G global cross-character dedup and chunked storage metrics |
| `check_mmd_compatibility` | `POST /api/v2/compatibility/preview` | Preview PMX + VMD bone/morph name compatibility and truncation/missing warnings |
| `index_parts` | `POST /api/v2/parts/index` | Trigger M4 read-only PMX & Blender part indexing (excluding rigidbody helpers) |
| `search_parts` | `GET /api/v2/parts` | Search indexed M4 wardrobe parts by keyword, slot, format, character, or asset |
| `extract_part_asset` | `POST /api/v2/parts/:id/extract` | Promote an indexed L1 part occurrence into a standalone L2 reusable Part Asset |
| `preview_audio_pairings` | `POST /api/v2/media/pairings/preview` | Preview M5 VMD motion + WAV audio pairings, duration alignment & sync offsets |
| `resolve_outfit_assembly` | `POST /api/v2/assemblies/resolve` | Resolve M7/M8 outfit dependency closure, slot conflicts & bone/texture warnings |
| `build_outfit_assembly` | `POST /api/v2/assemblies/build` | Build M8 L3 assembled outfit (BL Pass-2 verify and/or PMX `libMMD` round-trip check) |
| `list_categories` | `GET /api/v2/categories` | List custom library groups/categories and multi-category asset memberships |
| `assign_asset_categories` | `PUT /api/v2/assets/:id/categories` (+ optional `POST /api/v2/categories`) | Create custom groups and/or assign an asset to groups & custom `assetKind` |
| `list_references` | `GET /api/v2/references` | Search and filter Reference Image sets (`q`, `character`, `skin`, `refType`, `tag`, `categoryId`; lightweight metadata + `skinsByCharacter`, never embeds base64) |
| `get_reference_image` | `GET /api/v2/references` (or `/versions/:vid`) + `GET /api/blobs/:hash` | Fetch one reference sheet (current or historical `versionId`) on demand as a standard MCP multimodal `type: "image"` block (EXIF-stripped deterministic encoding for KV cache stability) |
| `create_reference_set` | `POST /api/v2/references` (+ optional `POST /api/v2/references/:id/images`) | Create a reference sheet set (with optional `skinName`) and optionally archive local PNG/JPEG/WebP/BMP images over HTTP (no SMB needed) |
| `upload_reference_image` | `POST /api/v2/references/:id/images` | Upload a local PNG/JPEG/WebP/BMP image read-only into an existing reference set (`versionLabel` & `replaceExisting=true` supported for clean same-filename revisions) |
| `update_reference_meta` | `PATCH /api/v2/references/:id` | Update a reference set's title, characterName, skinName, refType, tags, notes, and/or categoryIds |
| `delete_reference_image` | `DELETE /api/v2/references/:id/images/:fileId` | Remove a single image from the current version and retain prior versions |
| `delete_reference_set` | `DELETE /api/v2/references/:id` | Permanently delete a set and its version history after explicit user confirmation |
| `list_reference_versions` | `GET /api/v2/references/:id/versions` | List all historical versions of a reference set (lightweight metadata only, zero base64) |
| `get_reference_version` | `GET /api/v2/references/:id/versions/:versionId` | Inspect full metadata & image manifest (`fileId`, dimensions, hashes) for any historical reference version (zero base64) |
| `create_reference_version` | `POST /api/v2/references/:id/versions` | Create a named immutable snapshot version cloning the current reference set images |
| `update_reference_version` | `PATCH /api/v2/references/:id/versions/:versionId` | Update `versionLabel`, `message`, or `isRelease` annotation on an existing reference version |
| `restore_reference_version` | `POST /api/v2/references/:id/versions/:versionId/restore` | Non-destructively roll back a reference set to a historical version (creates a new current commit preserving all history) |

### Reference Image / Concept & 3-View Library Workflow (Skin Sub-Classification, Versioning & KV-Cache-Friendly Multimodal Reading)

AI agents (and `mvault.py`) organize character turnarounds, concept art, and outfit/hair/face/prop sheets under `character -> skin` (`skinName`), manage full version history, and inspect current or historical sheets directly over HTTP without mounting SMB:

1. **Discover (lightweight metadata only)**: Call `list_references` (`character`, `skin`, `refType`, `tag`, `categoryId`, `q`) — returns compact metadata, `skinsByCharacter`, and `images[].fileId` with **zero inline base64**, keeping context lean.
2. **Inspect current or historical versions on demand (standard MCP multimodal image)**: Call `list_reference_versions` / `get_reference_version` to browse history without base64, then call `get_reference_image` with `assetId` (+ optional `versionId`, `fileId` / `fileName` / `imageIndex`, default `maxWidth=1024`, `format="jpeg"`, `quality=85`). Returns a native MCP `{"type": "image", "data": "<base64>", "mimeType": "image/jpeg"}` content block plus compact JSON metadata (including `skinName`, `versionId`, `versionLabel`). Encoding strips EXIF/timestamps and flattens transparent PNG lineart onto `#ffffff` deterministically so repeated calls produce byte-identical base64 (preserving LLM KV/prompt cache hits); pass `original=true` for unmodified raw bytes (<= 8 MiB PNG/JPEG/WebP).
3. **Revise, snapshot & roll back**: Upload revised sheets via `upload_reference_image` (pass `replaceExisting=true` + optional `versionLabel` to supersede the same filename cleanly while preserving prior blobs), tag formal milestones via `create_reference_version` / `update_reference_version`, or non-destructively roll back via `restore_reference_version`.
4. **Archive & maintain**: Call `create_reference_set` (with optional `skinName` and local `imagePaths: [...]`), `update_reference_meta`, `delete_reference_image`, or `delete_reference_set` (`confirmPermanentDeletion: true` after explicit user confirmation).

### Optional Native MMD Cross-Check Adapter (`mmd_analyzer_client.py`)

Zero mandatory native dependencies: `model_vault_worker.mmd_analyzer_client` optionally invokes
the crash-isolated Rust FFI `mmd-analyzer` binary (or a configured local `libmmd` Python wheel
via `MODEL_VAULT_LIBMMD_PYTHON`) for read-only PMX/VMD cross-checking and parser build/hash
reporting, gracefully reporting `available: false` on ARM64 NAS / CI without native binaries.

### Example MCP Client Config (`mcp_config.json` / Claude / Antigravity)

```json
{
  "mcpServers": {
    "model-vault": {
      "command": "python",
      "args": ["-m", "model_vault_worker.mcp_server"],
      "env": {
        "PYTHONPATH": "f:\\blender\\model-manager\\python",
        "MODEL_VAULT_API_URL": "http://127.0.0.1:17420",
        "MODEL_VAULT_API_TOKEN": ""
      }
    }
  }
}
```

---

## Running Tests

```powershell
cd f:\blender\model-manager\python
pytest -v
```
