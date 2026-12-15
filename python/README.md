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

Exposes a zero-dependency JSON-RPC 2.0 MCP stdio server (**26 tools**) bridging AI agents to the Model Manager HTTP API (`http://127.0.0.1:17420`).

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
