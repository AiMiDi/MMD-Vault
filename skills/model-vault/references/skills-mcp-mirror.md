# SQL 技能库、经验库、URL MCP 与多地边缘镜像

返回总入口：[SKILL.md](../SKILL.md)

## 1. 远程 Streamable HTTP URL MCP（免本地 Python 进程）

服务端原生暴露 `/mcp` 与 `/api/mcp`（JSON-RPC 2.0 Streamable HTTP，协议版本 `2025-03-26` / `2024-11-05`，含 **20 个**技能/经验/仓库/镜像工具 + `skill://` Resources + `use_skill` Prompt）：

- **公网 / 远程端点**：`https://vault.990722337.xyz/mcp`（或 `http://<nas>:17420/mcp`）
- **认证**：公网请求需携带 `Authorization: Bearer <token>` 或 `X-Vault-Token: <token>`（LAN 直连遵循服务端防伪策略）。
- **Antigravity / Claude / Codex / Cursor 通用配置示例**：

```json
{
  "mcpServers": {
    "model-vault-remote": {
      "url": "https://vault.990722337.xyz/mcp",
      "headers": {
        "Authorization": "Bearer <YOUR_VAULT_TOKEN>"
      }
    }
  }
}
```

## 2. 多客户端本地技能同步（`skills`）

默认跳过 `.git/`、`__pycache__/`、`*.pyc`、`.DS_Store`、`Thumbs.db`、`.mv-skill-sync.json` 与 `.mv-skill-backups/`。本地同步状态按服务端 URL 隔离保存在 `<target_root>/.mv-skill-sync.json`（`servers[normalized_url].skills`），支持三方冲突检测（`in_sync` / `local_ahead` / `remote_ahead` / `conflict` / `local_only` / `remote_only`）。

| 客户端适配器 (`--target`) | 默认目录 |
| --- | --- |
| `antigravity` | `.agents/skills` |
| `claude` | `.claude/skills` |
| `codex` | `.codex/skills` |
| `cursor` | `.cursor/skills` |
| `custom` | 由 `--dir <path>` 直接指定 |

```powershell
$mv = "f:\blender\.agents\skills\model-vault\scripts\mvault.py"

# 1. 浏览、检索与读取单个伴随文件
python $mv skills list --scope blender-workspace
python $mv skills search "重拓扑"
python $mv skills show model-vault --file references/skills-mcp-mirror.md

# 2. 无损查看三方差异
python $mv skills diff --dir "f:\blender\.agents\skills"

# 3. 增量推送（跳过未变技能；可加 --dry-run 或 --include-agents-md）
python $mv skills push --dir "f:\blender\.agents\skills" --scope blender-workspace --changelog "sync skills" --dry-run
python $mv skills push --dir "f:\blender\.agents\skills" --scope blender-workspace --slug model-vault

# 4. 多客户端安全拉取（拒绝 symlink/Windows junction 越界，覆盖前自动时间戳备份 + 原子替换）
python $mv skills pull --target claude --dir "C:\my-project" --slug model-vault
python $mv skills pull --target codex --dir "C:\my-project" --dry-run
python $mv skills pull --target custom --dir "D:\shared-skills" --force
```

**安全不变量**：逐段检查符号链接与 Windows 目录联接（junction / `FILE_ATTRIBUTE_REPARSE_POINT`）及 `..`/盘符遍历；遇到 `conflict` 或 `local_modified` 默认拒绝覆盖，仅在显式 `--force` 时先备份至 `<target_root>/.mv-skill-backups/<slug>.<timestamp>/` 再执行 temp + `fsync` + `os.replace` 原子写入。

## 3. 跨设备经验库（`lessons`）

兼容 `auto-skill` 安全契约：服务端写入前自动脱敏密钥（`[REDACTED]`）。`tier=memory` 直写；`tier=rule|skill` 进入去重候选队列等待审批。

```powershell
python $mv lessons search "Blender 权重塌陷" --scope blender-workspace --limit 10
python $mv lessons record --title "标题" --problem "问题现象" --solution "解决方案" --tier memory --scope blender-workspace --tags "blender,rig"
python $mv lessons candidates --scope blender-workspace --status pending
python $mv lessons review <candidate_id> --action approve --tier rule
python $mv lessons budget --scope blender-workspace
```

## 4. 多地边缘镜像、LRU 缓存与占位提交（`mirror` / `placeholders`）

大文件跨站点推送时可先注册轻量占位提交（`placeholder` → `uploading` → `complete`），避免远端协作方误判缺失；边缘 NAS 节点以 `remote_stub` 同步全库元数据，按需 `hydrate` 拉取本体，并通过 LRU 回收未置顶缓存（永不回收置顶角色/资产/分支、本节点原创提交、活跃占位提交、技能库、缩略图与 GLB 预览）。

```powershell
# 查看与配置边缘镜像（省略 --remote-token 保留现有令牌）
python $mv mirror status
python $mv mirror config --show
python $mv mirror config --mode edge_mirror --remote-url "https://vault.990722337.xyz" --interval-mins 15 --max-cache-gb 50 --auto-hydrate on --pin-character "安克雷奇"

# 同步、按需拉取本体与 LRU 缓存回收
python $mv mirror sync --direction both
python $mv mirror hydrate <commit_id>
python $mv mirror evict --target-gb 40 --dry-run

# 管理占位提交
python $mv placeholders list
python $mv placeholders cancel <commit_id>
```
