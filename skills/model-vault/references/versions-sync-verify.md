# 版本管理、增量同步、离线下载、工作区与完整性校验

返回总入口：[SKILL.md](../SKILL.md)

## 常用工作流示例

```powershell
$mv = "f:\blender\.agents\skills\model-vault\scripts\mvault.py"

# 本地扫描 → 建快照（可带影子对齐/GLB预览侧车）→ 增量推送 NAS
& "f:\blender\.agents\skills\model-vault\scripts\start-local-bridge.ps1" -Background
python $mv --local scan
python $mv --local snapshot <variant_id> -m "腰部刚体与裙摆物理优化" --branch main --release --push-nas
# 若为 export_shadow 分支且已完成重导对齐：
python $mv --local snapshot <pmx_variant_id> -m "重导 PMX 并对齐源提交" --branch pmx/main --mark-shadow-synced --synced-source-commit-id <src_cid> --push-nas
# 若为含 .blend 的源提交且需顺带生成桌面 GLB 预览侧车：
python $mv --local snapshot <src_variant_id> -m "更新素体并生成 GLB" --generate-glb-preview --push-nas

# 分步推拉（pull 默认开启自动安全备份）
python $mv --local push <version_id>
python $mv --local pull <remote_version_id> --target-dir "F:\blender\_restore_preview"

# 版本对比（PMX 顶点/材质/骨骼/刚体/Joint/权重/贴图 + BLAKE3 文件差异）
python $mv compare <from_version_id> <to_version_id>

# v2 冻结下载计划与流式离线下载（核验字节长度与 BLAKE3）
python $mv download-plan <asset_or_variant_id> <commit_id> --scope full_project
python $mv download --plan <plan_id> --out "C:\temp\anchorage_v2.0.zip"

# 个人工作区状态与部分提交（未选路径保留基线引用）
python $mv --local ws-status <workspace_id>
python $mv --local ws-submit <workspace_id> -m "仅提交 PMX 与贴图修改" --path "PMX/AC_Sleep_v1.pmx"

# 存储统计、服务端按提交无回拉校验、发布包与整理维护
python $mv storage-stats
python $mv verify-commit <nas_commit_id> --compare-local <local_commit_id>
python $mv verify
python $mv export <version_id> --zip
python $mv organize <variant_id> --character "安克雷奇" --skin "睡衣" --name "偏肩长上衣" --tags "睡衣,PMX,Blender"
python $mv set-thumb <variant_id> "Z:\mmd-vault\models\_thumbnails\anchorage_sleep_shirt.png"
python $mv thumbs --variant <variant_id>
python $mv prune-empty
```

## 子命令速查

| 子命令 | 对应 API | 说明 |
| --- | --- | --- |
| `health` | `GET /api/health` | 检查服务端版本、模式（`docker`/`desktop`/`server`）、认证与路径 |
| `library [--character] [--search] [--limit]` | `GET /api/library` | 紧凑输出 角色→皮肤→变体 树及去重统计 |
| `scan [--workspace-root]` | `POST /api/scan` | 只读扫描工作区，发现新变体、PMX 指标与 SavePoints 历史 |
| `detail <variant_id> [--files]` | `GET /api/variants/:id` | 查看版本时间线、分支、PMX 指标与关联文件 |
| `snapshot <variant_id> -m "..." [--branch] [--label] [--release] [--push-nas] [--mark-shadow-synced] [--synced-source-commit-id] [--generate-glb-preview]` | `POST /api/variants/:id/versions` | 创建去重快照；支持同时推送 NAS、对齐导出影子或生成 `.blend` GLB 侧车 |
| `compare <from_id> <to_id>` | `POST /api/versions/compare` | 输出 PMX 结构差异表与 BLAKE3 文件变更 |
| `push <version_id> [--nas-url] [--nas-token]` | `POST /api/sync/push` | 本地增量去重推送至 NAS（未变贴图零上传；成功后非致命同步本地 GLB 侧车） |
| `pull <version_id> [--nas-url] [--target-dir] [--no-safety-backup]` | `POST /api/sync/pull` | 从 NAS 拉取版本到本地 CAS，默认先建安全备份，并尝试同步 GLB 侧车 |
| `download-plan <asset_id> <commit_id> [--scope] [--format] [--compare-with] [--file-id]` | `POST /api/v2/downloads/plan` | 预览冻结下载计划（大小/缺失依赖/路径冲突） |
| `download (--plan <id> \| <asset> <commit>) --out <path> [--allow-incomplete]` | `POST /api/v2/downloads` + `GET .../content` | 流式下载离线归档并核验字节长度与 BLAKE3 |
| `ws-status <workspace_id>` | `GET /api/v2/workspaces/:id/status` | 查看个人工作区副本状态、待提交改动与 Outbox |
| `ws-submit <workspace_id> -m "..." [--path ...] [--delete ...] [--expected-head] [--idempotency-key] [--no-push]` | `POST /api/v2/workspaces/:id/submit` | 基于基线合成部分/全量提交（支持乐观并发与幂等键） |
| `storage-stats` | `GET /api/v2/storage/stats` | 查看 M3G 全局分块与跨角色额外去重统计 |
| `compat --pmx-commit ... --vmd-commit ... [--pmx-file] [--vmd-file]` | `POST /api/v2/compatibility/preview` | 检查 PMX + VMD 骨骼/表情名称覆盖率与缺失/截断警告（物理需独立验收） |
| `verify-commit <commit_id> [--compare-local <cid>] [--mode full\|fast] [--concurrency]` | `POST /api/v2/commits/:id/verify` | 服务端无锁并发流式重算 BLAKE3 与 `manifestDigest`（零回拉带宽） |
| `verify` | `POST /api/vault/verify` | 全量复核 CAS 块 BLAKE3 完整性与去重健康度 |
| `export <version_id> [--out] [--zip] [--include-blend] [--no-readme]` | `POST /api/versions/:id/export` | 导出含 PMX + 贴图 + README 的干净发布包（目录或 ZIP） |
| `thumbs [--variant] [--mode auto\|fast\|blender] [--force]` | `POST /api/thumbnails/generate` | 触发 `.blend` 内嵌缩略图提取或渲染 |
| `organize <variant_id> [--name] [--character] [--skin] [--work-dir] [--tags]` | `PATCH /api/variants/:id` | 重命名、改标签或移动变体到指定角色/皮肤 |
| `set-thumb <variant_id> <image_path>` | `PUT /api/variants/:id/thumbnail` | 读取本地 PNG/JPG/WebP 上传更新变体封面 |
| `prune-empty` | `POST /api/variants/prune-empty` | 清理 0 版本的空变体以及随之变空的皮肤/角色 |
| `map-path <path>` | 本地双向转换 | 在 `/data/models/...` 与 `Z:\mmd-vault\models\...` 间互转路径 |

## 历史瘦身与 GC（MCP 专用安全护栏）

- `prune_version_history(assetId, versionIds, dryRun=true, skipProtected=false, runGc=true)`：预览或删除旧历史版本，严格保护分支头、标签、正式版、活跃版本、工作区、依赖与共享块。
- `run_vault_gc(dryRun=true)`：根追踪 GC，回收未引用 CAS 块/分块、不可达提交、过期导出、孤儿缩略图及失活的 `blob_preview_glbs` 侧车行（活跃 `.blend` 对应的 GLB 侧车受根保护）。
- 实删时必须先 `dryRun=true` 审查并获用户确认，再传 `dryRun=false, confirmPermanentDeletion=true`。

## 本地桥接脚本

`scripts/start-local-bridge.ps1 -Background`：只读挂载 `F:\blender`，仓库位于 `F:\blender\model-manager\.vault`，静态前端指向 `F:\blender\model-manager\dist`；若本机 `17420` 已健康运行则直接复用。
