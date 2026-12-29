---
name: model-vault
description: 管理本地与极空间 ARM64 NAS（http://192.168.31.77:17420）上的 3D 角色模型版本库与参考图库（Blender + PMX + 贴图 + MD + 参考三视图/设定图 + SavePoints）。用于查询模型与参考图、扫描工作区、创建去重快照与正式版、对比 PMX 结构差异、本地 F:\blender 与 NAS 增量同步、服务端哈希校验、管理部件衣柜与派生分支、BL/MD 源主干 + PMX 导出影子（export_shadow）、跨设备 .blend CAS GLB 3D 预览、生成缩略图、校验仓库及导出发布包。
---

# 3D 模型版本管理器（Model Vault · 本地 + ARM64 NAS）

通过工作区 MCP 插件 `model-vault`（**54 个工具**）或零依赖 CLI `scripts/mvault.py`（纯 Python 3 标准库，Windows PowerShell 5.1 UTF-8 安全）管理 `F:\blender` 与极空间 ARM64 NAS 历史仓库。

## 端点与路径映射

- **ARM64 NAS 主仓库（默认）**：`http://192.168.31.77:17420`（Web UI + REST API + BLAKE3/Zstd 内容寻址库 `/data/vault`）
- **NAS ↔ Windows SMB 路径映射**：`/data/models` ↔ `Z:\mmd-vault\models`（可用 `MODEL_VAULT_LOCAL_MODELS_ROOT` 覆盖）
  - 打开或检查 NAS 返回的 `/data/models/...` 模型前，先用 `map-path` 转为 `Z:\mmd-vault\models\...`。
- **本地 Windows 桥接（按需启动）**：`http://127.0.0.1:17420`（只读挂载 `F:\blender`；启动脚本 `scripts/start-local-bridge.ps1 -Background`）
- **认证与格式**：默认连 `MODEL_VAULT_API_URL` 或 NAS；`--local` 切到本机桥接；`--json` 输出原始 JSON；启用鉴权时传 `--token` 或设置 `MODEL_VAULT_API_TOKEN`。

## 按需读取功能路由表

仅在需要对应细节、完整参数或 MCP 工具契约时读取相应参考文档，避免一次加载全部说明：

| 任务领域 | 参考文档 | 涵盖内容 |
| --- | --- | --- |
| 版本快照、对比、推拉、离线下载、工作区提交、哈希校验、发布与 GC | [versions-sync-verify.md](references/versions-sync-verify.md) | `scan` / `snapshot` / `compare` / `push` / `pull` / `download` / `ws-*` / `verify-commit` / `export` / `organize` / `storage-stats` / `prune-empty` / GC |
| 分支图、可扩展槽位、装配配方（`exact_restore`/`free_compose`）、一致性验收与 PMX 导出影子 | [branches-shadows-parts.md](references/branches-shadows-parts.md) | `graph` / `branch` / `tag` / `part-slots` / `parts-*` / `part-bind` / `outfit-*` / `verify-assembly` / `branch-bind` / `branch-sync` / `branch-propagate` / `export_shadow` / NAS 组合元数据同步 |
| 跨设备 `.blend` CAS `.glb` 3D 预览侧车与无头 NAS 预览 | [preview-3d-glb.md](references/preview-3d-glb.md) | `preview-sources` / `generate-preview-glb` / `--generate-glb-preview` / 桌面端生成参数 / 无头 NAS 回源与自动同步 |
| 参考图库、版本回滚、AI 引用与完整 54 工具 MCP 清单 | [reference-library-mcp.md](references/reference-library-mcp.md) | `refs` / `ref-*` / 两步多模态读图 / `mmd-vault://` 解析 / 54 个 MCP 工具速查与客户端配置 |
| SQL 技能库、经验库、URL MCP 与多地边缘镜像 | [skills-mcp-mirror.md](references/skills-mcp-mirror.md) | `skills` 多客户端同步 / `lessons` / `mirror` / `placeholders` / `https://vault.990722337.xyz/mcp` |

## 高频 CLI 速查（`scripts/mvault.py`）

```powershell
$mv = "f:\blender\.agents\skills\model-vault\scripts\mvault.py"

# 1. 体检、库总览与路径互转
python $mv health
python $mv library --character "安克雷奇"
python $mv detail <variant_id>
python $mv map-path "/data/models/安克雷奇_正式版1/01_PMX/01_Body"

# 2. 本地扫描、建快照、推 NAS 与差异对比
& "f:\blender\.agents\skills\model-vault\scripts\start-local-bridge.ps1" -Background
python $mv --local scan
python $mv --local snapshot <variant_id> -m "变更说明" --branch main --push-nas
python $mv compare <from_version_id> <to_version_id>

# 3. 服务端按提交哈希校验（零回拉带宽）
python $mv verify-commit <nas_commit_id> --compare-local <local_commit_id>

# 4. 槽位注册表、装配一致性验收、PMX 导出影子与 3D 预览源
python $mv part-slots list
python $mv --local verify-assembly <commit_id> --pose-bones "頭,上半身"
python $mv mark-shadow-synced <comp_id> --source-commit-id <src_cid> -m "已重导 PMX"
python $mv preview-sources <commit_id>
```

## 关键安全准则

1. **写操作前先体检**：先跑 `health` 确认目标是 NAS（`192.168.31.77:17420`）还是本机桥接（`127.0.0.1:17420`），避免把本地快照打到无本机磁盘权限的 NAS；提交或同步前核对未跟踪的临时文件。
2. **禁止无保护覆写工作区**：`pull` / `restore` 保持 `createSafetyBackup=true`（勿随意加 `--no-safety-backup`），大回退优先先恢复到临时目录核验。
3. **只读扫描与导出隔离**：`scan` 严格只读 `F:\blender`；`export` 目标放在仓库 `exports/` 或外部发布目录，避免污染下次扫描。
4. **先摘要后下钻**：优先用紧凑文本输出，仅脚本联动或字段核对时追加 `--json`。
5. **删除与 GC 须先预览确认**：历史裁剪、GC、删除参考图集前必须先走 `dryRun=true` 并获得用户明确确认后，才可传 `confirmPermanentDeletion=true`。
