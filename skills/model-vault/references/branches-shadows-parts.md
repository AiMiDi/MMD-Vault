# 分支图、部件衣柜、派生分支传播与 PMX 导出影子

返回总入口：[SKILL.md](../SKILL.md)

## 1. v2 分支图与轻量分支/标签

```powershell
$mv = "f:\blender\.agents\skills\model-vault\scripts\mvault.py"

python $mv graph <asset_or_variant_id>
python $mv branch <asset_or_variant_id> "实验/发片优化" --from <old_commit_id>
python $mv tag <asset_or_variant_id> "release-v2.0" --from <commit_id> --protected
```

轻量分支与标签仅新建引用指针（0 字节模型载荷，不修改工作目录或 `main`）。

## 2. 可扩展部件槽位注册表、部件衣柜、音频配对、装配配方与分组

内置 11 个标准槽位（`part_slot_registry`，已将 `head` 与 `body` 拆离）：`body`（素体，`base`）、`head`（头/脸，`exclusive`）、`top`（上装）、`bottom`（下装）、`outfit`（整套服装）、`shoes`（鞋履）、`hair`（发型）、`accessory`（配饰，`multi`）、`material`（材质方案，`multi`）、`physics`（物理预设，`multi`）、`other`（其他，`multi`）。自定义槽位（如 `ears`、`tail`）使用小写键 `^[a-z0-9][a-z0-9_-]{0,31}$`，由 `GET/PUT /api/v2/parts/slots` 管理；分类时自定义槽位优先匹配，防止“眼罩/发饰”误入 `head`/`hair`。

```powershell
# 槽位注册表管理
python $mv part-slots list
python $mv part-slots add --key ears --label "兽耳" --role exclusive --keywords "ear,ears,兽耳,猫耳" --draw-order 65
python $mv part-slots set-json "slots.json"

# 部件索引、自定义槽位检索与重绑
python $mv --local parts-index --commit <commit_id>
python $mv parts-search --slot head --q "眼"
python $mv part-bind <part_id> --slot ears --review-state confirmed --notes "兽耳独立槽位"
python $mv --local part-extract <part_id> --name "偏肩长上衣" --include-blend

# 音频配对、L3 搭配装配（支持 AssemblyRecipeV1）与一致性验收
python $mv audio-pairings --commit <vmd_commit_id> --extra-audio-commit <wav_commit_id>
python $mv outfit-resolve --name "安克雷奇_睡衣组合" --slot "body:<body_aid>:<body_cid>" --slot "head:<head_aid>:<head_cid>" --slot "top:<part_aid>:<part_cid>"
python $mv --local outfit-build --name "安克雷奇_睡衣组合" --slot "body:<body_aid>:<body_cid>" --slot "top:<part_aid>:<part_cid>" --format blend --assembly-mode free_compose --recipe-json recipe.json
python $mv --local verify-assembly <commit_id> --reference-blend "D:\refs\orig.blend" --pose-bones "頭,腕.L" --max-vertex-delta 0.0001
python $mv outfits --kind outfit
python $mv categories --create "碧蓝航线 · 精修" --kind custom --color "#38bdf8"
python $mv assign-group <asset_id> --category-id <cat_id> --kind model
```

### 声明式装配配方（`AssemblyRecipeV1`）与核心策略

通过 `--recipe-json <file_or_json>` / `--assembly-mode`（或 MCP `recipe` 参数）为 `outfit-build`、`branch-bind`、`branch-sync`（以 `overrideRecipe` 字段透传）传入：
- `mode`：
  - `free_compose`（默认）：自由组合槽位。PMX 支持 `materialDrawOrder` 重排（含 `"slot:<key>"` 通配符）、`modelInfo` 保留或覆写、`texturePolicy`（`preserve_aliases` / `dedup` / `rewrite_on_collision`）、`extraAssetPaths` 零拷贝保留未引用贴图（如 `hair_flow.png`）、`displayFramePolicy`（`merge_by_name` / `prefix`）。
  - `exact_restore`：PMX 无损原样还原。基于拆分期写入的 `pmx_exact_restore_manifest.json` 校验来源哈希与材质完整分区，精确还原原始索引宽度、别名贴图、未分配骨骼/Morph/刚体/Joint 及显示框；若 `strictExactRestore: true` 不一致时报错中止，否则输出 `EXACT_RESTORE_FALLBACK` 警告并平滑回退 `free_compose`。
  - `file_overlay`：仅按文件层三方合并/覆盖。
- `baseSlot`：基线槽位键（默认 `"body"`，若缺失则取注册表首个 `base` 角色槽位）。
- `blender.armatureMergePolicy`：
  - `merge_incremental_bones`（默认）：拓扑父优先将部件独有骨骼增量合入基线骨架（保留滚动角、约束、IK 限位、自定义形态、`boneRemapMap` 重映射、Blender 4.x/5.x `collections` 与驱动器重定向）。
  - `rebind_only`：仅重绑网格到基线骨架并告警未匹配顶点组。
  - `keep_separate`：保留部件骨架于 `MV_AssembledParts` 并挂载至基线骨架。
  - `preservePhysicsHelpers: true` 将刚体/Joint 辅助体保留在 `MV_AssembledPhysics`。
- `blender.verify` & Pass-2 一致性验收（`POST /api/v2/commits/:id/verify-assembly`）：重开产物核验驱动器（`checkDrivers`）、形态键（`checkShapeKeys`）、旋转姿态与 NaN 检查（`poseTestBones`）及可选参考 `.blend` 逐网格比对（`referenceBlendPath` / `referenceCommitId`、`maxVertexDelta` 默认 `1e-4`）；无头 NAS 对 `.blend` 返回 `400 BLENDER_UNAVAILABLE`，对 `.pmx` 走纯 Rust 完整性校验。
- `hooks`：仅桌面端允许（无头返回 `400 HOOKS_DESKTOP_ONLY`），限定于 `<vault_root>/assembly_hooks/` 白名单 `.py` 文件（禁用自动执行并限时运行）。

### NAS 组合元数据双向同步（非致命）

推/拉版本时自动非致命调用 `POST /api/v2/sync/compositions` 与 `GET /api/v2/sync/compositions/:asset_id?commitId=...`：
- 通过 `AssetSyncRef`（含 `hintCommitId`）容错解析跨端可能不同的 `assetId`；
- 按 `(resolved_asset_id, branch_name)` 幂等 upsert 分支配置（含 `recipe`、`assembly_slots`、`dependencies`），缺失引用置 `NULL` 并告警而不触发外键失败；
- 遇到旧版 NAS（`404`/`405`/`501`）仅记警告，不阻断版本推拉。

## 3. BL/MD 部件驱动派生分支与素体自动传播（`branchRole: "source"`）

```powershell
python $mv branch-parts <asset_id>
python $mv branch-bind <asset_id> "hair/披发" --base-branch main --slot "hair:<hair_part_aid>@main" --auto-sync --create-branch --run-initial-sync
python $mv branch-bind <asset_id> "outfit/长上衣" --base-branch main --slot "top:l1:<occ_id>" --auto-extract-l1 --mode auto
python $mv branch-sync-preview <comp_id>
python $mv branch-sync <comp_id> -m "同步素体 v2" --resolve "tex/shared.png=base"
python $mv branch-propagate <asset_id> --base-branch main
python $mv branch-bind <asset_id> --unbind <comp_id>
```

**工作流要点**：
- 先用 `index_parts` + `search_parts` / `update_part_binding` 整理 L1/L2 部件；
- 绑定的槽位支持 L2 `part_asset`（`follow_branch` / `pinned_commit`）、可自动提取的 L1 `part_occurrence` 或分支本地 `branch_overlay`；
- 漂移状态：`up_to_date` / `base_updated` / `part_updated` / `both_updated` / `conflict` / `needs_desktop_rebuild` / `upstream_missing`；
- 无头 ARM64 NAS 上 `.blend` 组合不会伪造成功，而是标记 `needs_desktop_rebuild` 交由 Windows 桌面端完成；
- 同资产同步自动写入双父 DAG 边并在 `dependencies` 与 GC 根中保护上游提交。

## 4. BL/MD 源主干 + PMX 导出影子分支（`branchRole: "export_shadow"`）

PMX 通常是 Blender/MD 源工程的导出产物，而非可逆合并的源分支。将 PMX 分支标记为 `export_shadow` 后：
- **强制禁止自动覆盖**：服务端与客户端均强制 `autoSync=false`，跳过 `runInitialSync`，`preview-sync` 返回 `canSync: false`，手动 `sync` 返回 `400 EXPORT_SHADOW_MANUAL_ONLY`，`propagate-sync` 即使在 `onlyAutoSync=false` 时也始终跳过 `export_shadow`。
- **允许跨资产绑定 `main`**：同资产仍禁止 `branchName=="main"`，跨资产 `export_shadow`（`baseAssetId != assetId`）允许追踪源主干并做环检测。
- **保留漂移提醒**：源工程推进后影子分支变为 `base_updated`；在 PmxEditor 调优期间提交影子快照时，除非显式传 `markShadowSynced=true`，否则**不会**推进 `lastSyncedBaseCommitId`，保留待重导提示。
- **手动对齐与溯源依赖**：重导 PMX 后执行 `mark-shadow-synced`（或快照加 `--mark-shadow-synced`），在影子提交上写入 `role='exported_from'` 依赖并对齐 `lastSyncedBaseCommitId` / `lastSyncedBranchCommitId`。

```powershell
# 绑定跨资产 PMX 导出影子分支
python $mv branch-bind <pmx_asset_id> "pmx/main" `
  --base-asset <source_asset_id> --base-branch main `
  --branch-role export_shadow --source-commit-id <source_commit_id>

# 方式 A：重导提交快照时一步对齐
python $mv --local snapshot <pmx_variant_id> -m "重导 PMX 并对齐源提交" `
  --branch pmx/main --mark-shadow-synced --synced-source-commit-id <source_commit_id> --push-nas

# 方式 B：单独登记已对齐（默认取上游 HEAD 与影子 HEAD）
python $mv mark-shadow-synced <comp_id> `
  --source-commit-id <source_commit_id> --shadow-commit-id <shadow_commit_id> -m "已核对重导"
```

## 子命令速查

| 子命令 | 对应 API | 说明 |
| --- | --- | --- |
| `graph <asset_id>` | `GET /api/v2/assets/:id/graph` | 查看分支/标签与多父提交 DAG 图 |
| `branch <asset_id> <name> --from <cid> [--protected]` | `POST /api/v2/assets/:id/refs` | 从历史节点创建轻量分支 |
| `tag <asset_id> <name> --from <cid> [--protected]` | `POST /api/v2/assets/:id/refs` | 为历史节点打标签 |
| `part-slots [list\|add\|set-json]` | `GET/PUT /api/v2/parts/slots` | 查看、新增或批量保存可扩展部件槽位注册表（含内置 `head`） |
| `parts-index --commit <cid> [--file] [--no-blend]` | `POST /api/v2/parts/index` | 触发 M4 只读部件索引 |
| `parts-search`（别名 `part-search`）`[--q] [--slot] [--character] [--format] [--level]` | `GET /api/v2/parts` | 检索 M4 部件衣柜（支持任意自定义槽位键如 `head`/`ears`） |
| `part-bind <part_id> [--slot] [--display-name] [--review-state] [--tags] [--notes]` | `PATCH /api/v2/parts/:id/binding` | 人工修改部件槽位与核验信息（支持任意自定义槽位键） |
| `part-extract <part_id> [--name] [--branch] [--include-blend]` | `POST /api/v2/parts/:id/extract` | 将 L1 部件提取为独立 L2 部件资产（PMX 写入无损还原清单） |
| `audio-pairings --commit <cid> [--extra-audio-commit]` | `POST /api/v2/media/pairings/preview` | 预览 VMD 与 WAV 候选配对 |
| `outfit-resolve --slot slot:asset:commit [--name] [--output]` | `POST /api/v2/assemblies/resolve` | 解析搭配依赖闭包、冲突与 4D 兼容报告 |
| `outfit-build (--outfit-commit \| --slot ...) [--format] [--recipe-json] [--assembly-mode] [--save-as-asset]` | `POST /api/v2/assemblies/build` | 构建 L2/L3 搭配装配产物（支持 `AssemblyRecipeV1`） |
| `verify-assembly <commit_id> [--reference-blend\|--reference-commit] [--pose-bones] [--max-vertex-delta]` | `POST /api/v2/commits/:id/verify-assembly` | 执行 Pass-2 装配一致性验收（驱动/形态键/姿态/参考对比） |
| `outfits [--kind outfit\|scene]` | `GET /api/v2/assemblies` | 列出已保存的搭配与演出工程 |
| `branch-parts <asset_id>` | `GET /api/v2/assets/:id/branch-compositions` | 查看派生配置、漂移状态与下游依赖（影子标记 `[PMX影子]`） |
| `branch-bind <asset_id> <branch> [--base-asset] [--base-branch] [--branch-role source\|export_shadow] [--source-commit-id] [--slot ...] [--recipe-json] [--assembly-mode] [--unbind <cid>]` | `PUT/DELETE /api/v2/assets/:id/branch-compositions` | 绑定/更新派生或导出影子分支（或 `--unbind` 解绑） |
| `branch-sync-preview <comp_id> [--mode] [--allow-texture-rewrite]` | `POST /api/v2/branch-compositions/:id/preview-sync` | 预览同步差异、冲突与兼容性 |
| `branch-sync <comp_id> [--resolve p=base\|branch] [--recipe-json] [--assembly-mode] [-m] [--no-cascade]` | `POST /api/v2/branch-compositions/:id/sync` | 执行派生分支同步（配方以 `overrideRecipe` 传递；`export_shadow` 禁止调用） |
| `branch-propagate <asset_id> [--base-branch] [--comp-id] [--only-auto]` | `POST /api/v2/assets/:id/propagate-sync` | 拓扑批量同步派生分支（始终跳过 `export_shadow`） |
| `mark-shadow-synced <comp_id> [--source-commit-id] [--shadow-commit-id] [-m]` | `POST /api/v2/branch-compositions/:id/mark-synced` | 手动对齐 `export_shadow` 并写入 `exported_from` 依赖 |
| `categories [--kind] [--create <name>] [--parent] [--color]` | `GET/POST /api/v2/categories` | 查看或新建自定义分组 |
| `assign-group <asset_id> --category-id <id> [--kind]` | `PUT /api/v2/assets/:id/categories` | 将资产归入自定义分组或修改类型 |
