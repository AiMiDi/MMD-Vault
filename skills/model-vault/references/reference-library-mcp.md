# 参考图库、AI 引用解析与完整 54 工具 MCP 参考

返回总入口：[SKILL.md](../SKILL.md)

## 1. 参考图与三视图库（角色→皮肤子分类 + 版本回滚 + 多模态看图）

```powershell
$mv = "f:\blender\.agents\skills\model-vault\scripts\mvault.py"

# 检索（--skin __none__ 筛选未分皮肤）
python $mv refs --character "安克雷奇" --skin "睡衣" --type turnaround
# 新建并经 HTTP 只读上传多张本地图
python $mv ref-create --title "安克雷奇 · 睡衣三视图" --character "安克雷奇" --skin "睡衣" --type turnaround --tags "三视图,睡衣" --notes "正面+侧面比例基准" --images "D:\refs\front.png" "D:\refs\side.png"
# 追加或同名覆盖为新版本（保留旧版历史）
python $mv ref-upload <ref_asset_id> --file "D:\refs\front.png" --replace --version-label "v2" --message "重绘正面比例"
python $mv ref-update <ref_asset_id> --skin "睡衣" --tags "三视图,睡衣,已核对" --notes "补全背面发饰细节"
# 版本回看、快照、无损回滚与按需下载导出
python $mv ref-versions <ref_asset_id>
python $mv ref-version <ref_asset_id> <old_version_id>
python $mv ref-fetch <ref_asset_id> --version-id <old_version_id> --index 0 --max-width 1024 --format jpeg --out "C:\temp\front.jpg"
python $mv ref-snapshot <ref_asset_id> --version-label "v2.0-定稿" --message "正式三视图定稿" --release
python $mv ref-restore <ref_asset_id> <old_version_id> --message "回退到 v1 正面版"
```

**两步多模态读图最佳实践**：先调 `list_references` / `list_reference_versions` / `get_reference_version`（纯元数据、零 base64）获取 `assetId`、`versionId`、`fileId`，再按需调 `get_reference_image(assetId, fileId, versionId?)`（默认 `maxWidth=1024`、`format="jpeg"`、`quality=85`，去 EXIF 确定性编码且透明线稿自动合成白底 `#ffffff`；需原图字节时传 `original=true`）。

## 2. 解析用户粘贴的 `mmd-vault://` AI 引用

可先调 `resolve_ai_ref(ref)` 在服务端解析为完整 ID，或直接映射调用对应 MCP 工具（若含 `dir=/data/models/...` 且需本机 Blender/PE 打开，再用 `map-path` 转为 `Z:\mmd-vault\models\...`）：

| 引用格式 | 直接映射的 MCP 工具 |
| --- | --- |
| `mmd-vault://a/...` 或 `mmd-vault://asset/<variantId>` | `get_variant_versions` / `get_asset_graph` / `plan_version_download` |
| `mmd-vault://v/...` 或 `mmd-vault://version/<variantId>@<label>` | `compare_model_versions` / `plan_version_download` / `export_release_package` / `check_mmd_compatibility` |
| `mmd-vault://r/...` 或 `mmd-vault://reference/<assetId>[@<ver>]/<fileId>` | `get_reference_image(ref=...)` 或 `get_reference_image(assetId, fileId, versionId?)` |
| `mmd-vault://reference/<assetId>` | `list_references` / `list_reference_versions` / `get_reference_image` / `upload_reference_image` |
| `mmd-vault://m/...` 或 `mmd-vault://media/<variantId>@<label>` | `preview_audio_pairings` / `check_mmd_compatibility` |
| `mmd-vault://p/...` 或 `mmd-vault://part/<partId>` | `extract_part_asset` / `resolve_outfit_assembly` |

## 3. 全部 54 个 MCP 工具清单

- **v1 基础与整理（10）**：`list_models`、`scan_workspace`、`get_variant_versions`、`create_version_snapshot`（支持 `expectedHeadId`/`idempotencyKey`/`markShadowSynced`/`syncedSourceCommitId`/`generateGlbPreview`）、`compare_model_versions`、`generate_preview_thumbnail`、`export_release_package`、`organize_variant`、`update_variant_thumbnail`、`prune_empty_variants`。
- **v2 分支图、校验、下载、工作区、存储与兼容（9）**：`get_asset_graph`、`create_branch_or_tag`、`verify_commit_integrity`、`plan_version_download`、`download_version_package`、`get_workspace_status`、`submit_workspace_changes`、`get_storage_stats`、`check_mmd_compatibility`。
- **v2 M4–M9 部件衣柜、可扩展槽位、媒体配对、L3 搭配装配与分组（10）**：`index_parts`、`search_parts`（支持自定义槽位键如 `head`/`ears`/`tail`）、`manage_part_slots`（`action: "list"|"save"`）、`extract_part_asset`、`preview_audio_pairings`、`resolve_outfit_assembly`、`build_outfit_assembly`（支持 `recipe: AssemblyRecipeV1`）、`verify_assembly_consistency`（支持 `referenceBlendPath`/`referenceCommitId`/`poseTestBones`/`maxVertexDelta`/`checkDrivers`/`checkShapeKeys`）、`list_categories`、`assign_asset_categories`。
- **v2 派生分支、PMX 导出影子、GLB 3D 预览与绑定（10）**：`list_branch_compositions`、`configure_branch_composition`（支持 `deleteCompositionId`、`branchRole: "source"|"export_shadow"`、`sourceCommitId`、`recipe`）、`mark_shadow_synced`、`preview_branch_sync`、`sync_branch_composition`（支持 `recipe` 转发为 `overrideRecipe`）、`propagate_base_updates`、`get_commit_preview_sources`、`generate_commit_preview_glb`、`list_saved_assemblies`、`update_part_binding`（支持自定义槽位键）。
- **v2 历史瘦身、GC 与 AI 引用（3）**：`prune_version_history`（默认 `dryRun=true`）、`run_vault_gc`（默认 `dryRun=true`）、`resolve_ai_ref`。
- **v2 参考图与三视图库（12）**：`list_references`、`get_reference_image`、`create_reference_set`、`upload_reference_image`、`update_reference_meta`、`delete_reference_image`、`delete_reference_set`（需 `confirmPermanentDeletion=true`）、`list_reference_versions`、`get_reference_version`、`create_reference_version`、`update_reference_version`、`restore_reference_version`。

## 4. MCP 客户端配置复用

工作区插件已预置于 `f:\blender\.agents\plugins\model-vault\`（`plugin.json` + `mcp_config.json`）。如需在其他 MCP 客户端复用：

```json
{
  "mcpServers": {
    "model-vault": {
      "command": "C:\\Users\\aimidi\\miniconda3\\python.exe",
      "args": ["-m", "model_vault_worker.mcp_server"],
      "env": {
        "PYTHONPATH": "f:\\blender\\model-manager\\python",
        "MODEL_VAULT_API_URL": "http://192.168.31.77:17420",
        "MODEL_VAULT_LOCAL_MODELS_ROOT": "Z:\\mmd-vault\\models"
      }
    }
  }
}
```
