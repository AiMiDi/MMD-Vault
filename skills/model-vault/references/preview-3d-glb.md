# 跨设备 `.blend` CAS `.glb` 3D 预览侧车

返回总入口：[SKILL.md](../SKILL.md)

## 设计原则

- **零污染 `version_files`**：轻量化 `.glb` 预览字节存储在 CAS `objects/` + 独立侧车表 `blob_preview_glbs`（主键为源 `.blend` 的 `source_blake3_hash`），绝不混入版本原始文件清单，也绝不改写源 `.blend`。
- **离线 WebGL 友好**：Blender 后台以 `--factory-startup --disable-autoexec` 仅在内存中导出（默认 `draco=False`，不依赖外部 WASM），自动限制 `SUBSURF`、按比例缩放超大贴图，并为 NPR / `mmd_shader` 材质接出显示用 `Principled BSDF`。
- **无头 NAS 安全**：ARM64 NAS 无需安装 Blender；桌面端生成的 `.glb` 通过 `GET /api/v2/previews/glb/:source_hash` 与 `PUT /api/v2/previews/glb/:source_hash` 随 `push`/`pull` **非致命自动同步**，Web 端通过 `/api/blobs/<glb_hash>`（`Content-Type: model/gltf-binary`）鉴权加载渲染。
- **GC 根保护**：源 `.blend` 可达时，对应 `glb_blake3_hash` 自动受保护；源 `.blend` 被清理且过宽限期后，孤儿侧车行与 GLB 块会被 GC 回收。

## CLI 用法

```powershell
$mv = "f:\blender\.agents\skills\model-vault\scripts\mvault.py"

# 1. 无头安全查看任意提交的 3D 预览源（PMX、.blend+GLB侧车、关联影子分支、上游源提交）
python $mv preview-sources <commit_id>

# 2. 桌面端调用 Blender 生成（或命中复用）CAS 托管的 .glb 预览侧车
python $mv --local generate-preview-glb <commit_id> --max-texture-size 1024 --image-format WEBP
# 强制重生成并指定 .blend fileId：
python $mv --local generate-preview-glb <commit_id> --file-id <blend_file_id> --force --image-format JPEG

# 3. 创建快照时顺带非致命生成 GLB 侧车（推送 NAS 时自动同步）
python $mv --local snapshot <variant_id> -m "精修素体并生成 GLB 预览" --generate-glb-preview --push-nas
```

## API 与 MCP 对照

| 操作 | CLI / MCP | HTTP 路由 | 无头 NAS 可用性 |
| --- | --- | --- | --- |
| 查询预览源与关联影子 | `preview-sources` / `get_commit_preview_sources` | `GET /api/v2/commits/:id/preview-sources` | 可用 |
| 生成 `.blend` GLB 侧车 | `generate-preview-glb` / `generate_commit_preview_glb` | `POST /api/v2/commits/:id/preview-glb` | 仅桌面端（无头返回 `403`） |
| 探测/上传侧车（同步内部） | — | `GET/PUT /api/v2/previews/glb/:source_hash` | 可用（上限 `128 MiB`，校验 `glTF` magic 与可选 `X-Vault-Glb-Hash`） |
| 读取 GLB 字节 | — | `GET /api/blobs/:glb_hash` | 可用（`model/gltf-binary`） |

## 常用参数

- `generate-preview-glb` / `generate_commit_preview_glb`：
  - `fileId`（`--file-id`）：可选指定提交内某一个 `.blend`；
  - `force`（`--force`）：忽略已有缓存强制重导；
  - `maxTextureSize`（`--max-texture-size`）：最大贴图边长像素（默认 `1024`，`0` 表示不缩放）；
  - `imageFormat`（`--image-format`）：`WEBP`（默认，兼容回退 `JPEG` / `AUTO`）、`JPEG` 或 `AUTO`。
