# MMD-Vault

[English](README.en.md) · [多地协作](#多地协作与边缘缓存) · [Windows](#windows-桌面端) · [NAS 部署](docs/nas-docker-deploy.md#2-用-compose-部署和更新) · [CLI / MCP](python/README.md)

Blender 和 MMD 的资产库与多端协作工具。按封面管理模型和场景，按角色/皮肤归档三视图与设定稿，并把 `.blend`、PMX、贴图、工具插件与 AI 技能统一纳入 BLAKE3 内容寻址（CAS）版本库。

![动作音频界面，左侧选择跑步片段，右侧用木偶预览第 30 帧](docs/images/motion.png)

在「动作音频」里先用木偶挑一段 VMD，再暂停，点「选择 PMX」换上自己的模型，从同一帧继续播放。浏览器在本机完成渲染，也能开启 [60 Hz 物理演算](docs/nas-docker-deploy.md#网页预览在哪里运行)查看头发和裙摆的摆动。

## 保存和取回版本

![工程目录保存快照到本机或 NAS，旧版可以下载为副本，浏览器按需读取文件](docs/images/workflow.svg)

扫描只建索引，原文件留在原处。修改前后各存一份快照，点「多选对比」就能查看刚体、关节和贴图差异；下载旧版会得到一份独立副本。

- **源主干与影子分支**　支持以 Blender / Marvelous Designer（BL/MD）工程作为主干并自动联动派生分支，PMX 导出分支可折叠为影子分支，保持主版本线清晰。
- **跨设备 3D 预览与看图**　支持为 `.blend` 资产生成 CAS `.glb` 预览文件，在无 Blender 的网页端或另一台设备直接查看 3D 模型；分支 DAG 图支持全屏展开，参考图支持放大查看。

<details>
<summary>查看对比示例 · 夏季演出服 v1.2 → v1.3</summary>

![PMX 版本差异界面，示例中增加了 32 个刚体，修改了两张贴图](docs/images/pmx-diff.png)

</details>

## 部件拆装与换装装配

![BL/MD 源工程主干通过自定义部件槽位库进行 exact_restore 无损还原或 free_compose 自由装配，自动联动长发与双马尾派生分支并折叠 PMX 导出影子，同时从 .blend 生成 CAS .glb 供跨设备网页 3D 预览](docs/images/branch-assembly.svg)

- **自定义槽位与跨端同步**　在内置槽位（素体、头/脸、上装、下装、整套服装、鞋履、头发等）之外，支持自定义部件槽位并与远端 NAS 同步。
- **双模式装配**　支持 `exact_restore` 无损精确还原（校验 PMX 逐字节一致）与 `free_compose` 自由组合装配，自动处理增量骨架、足 IK 保留及物理刚体去重合并。

## 制作工程与版本管理（v0.4.0，`工程`）

把一次 MV、短片或建模项目的本地工程目录与所引用的跨资产清单纳入同一个版本化视图，关联关系和文件本体均受 BLAKE3 CAS 去重与 GC/LRU 保护（软删除前不回收）：

- **分支、标签与正式版里程碑**　支持从任意历史修订创建轻量分支与标签、一键切换活动分支（`main` 与当前活动分支受保护），编辑修订的 `versionLabel`、`changelog` 与 `isRelease` 正式版标记；打包上传快照时可直接指定目标分支、版本标签与正式版状态。
- **修订级引用快照与双维差异对比**　每个新修订自动记录当时的跨资产引用快照，查看历史修订时同步呈现对应引用；选择任意两个修订即可对比文件增/改/删、总体积变化以及 PMX/BL/VMD 等引用变更。
- **非破坏性回滚与安全裁剪**　回滚以创建新修订 `r(MAX+1)` 的方式还原目标版本文件，并可选择同步恢复当时的引用清单，完整保留历史记录；历史裁剪支持按修订号或每分支保留最新 N 版，自动保护当前 `HEAD`、分支头、标签与正式版并维持 DAG 连通。
- **可扩展跨资产引用与依赖体检**　支持把 `pmx`、`blend`、`vmd`、`audio`、`stage`、`tool_bundle`、`reference_set`、`external` 以及任意自定义类型（1–64 字符）绑定到工程；一键扫描区分 `ok`、`outdated`、`not_hydrated`、`missing_metadata` 与 `external`。
- **可取消 `.zst` 打包快照与安全恢复**　桌面端按增量跳过已存在 blob，将新增/变更文件以零重压缩 `.zst` 透传批次打包上传（单批最多 1024 个 blob / 48 MiB 原始字节，支持端到端取消且不提交半成品修订）；跨机恢复先预览增删改差异，覆写前自动备份到 `.mv-project-backup-<timestamp>`，并可选 `exactMirror`。

## 多地协作与边缘缓存

![主工作站推送快照、PE/Blender 工具插件包与 AI 技能至 ARM64 NAS 主服务端（BLAKE3+Zstd CAS 与 SQLite FTS5 + 原生 /mcp），异地电脑通过 Edge 镜像弱网同步占位快照、固定本地缓存、查看实时速率、一键对齐插件、自动落盘 .agents/.claude/.codex/.cursor 并支持一键原地自升级](docs/images/multi-site-collab.svg)

- **多端架构**　以 ARM64 NAS 作为主服务端（Docker 容器，1 GiB 内存设备可用），支持多台 Windows 桌面端直连或启用 Edge 边缘镜像缓存节点。
- **弱网与缓存优化**　内置延迟与带宽测速；上传大资产时先创建占位快照（Placeholder）再后台增量同步；模型推拉与按需回填（`push` / `pull` / `hydrate`）支持零重压缩 `.zst` 透传打包传输（`X-Vault-Accept-Zstd-Bundle: 1`，单批最多 1024 个 blob，写入前 fail-closed 校验 BLAKE3），避免重复解压再压缩；模型库支持按目录或单模型一键固定到本地缓存，并提供缩略图显示开关（关闭后不发缩略图请求）；顶栏实时显示上下传速率与任务进度中心。
- **本机桌面端 MCP 边缘缓存加速**　启用边缘镜像的 Windows 桌面端在本机 `http://127.0.0.1:17420/mcp` 暴露加速端点：读请求优先命中本机缓存、未命中或空列表自动回源主 NAS、写操作写穿主 NAS 并带防回环校验，工作区 Python MCP 与 `mvault.py` 也会自动探测该本机节点。
- **参考图默认缓存本地**　边缘镜像默认开启 `syncReferences: true`，Pull 同步自动通过 `.zst` 批次全量拉取参考图集并在 LRU 回收时予以保护；桌面端在 `NAS 库` 模式下通过本地代理透明命中本机 CAS 缓存（`X-Vault-Local-Cache: HIT`，约 1 ms），并在浏览 `<= 32 MiB` 图片时经 BLAKE3 校验自动写穿本地 CAS。
- **远程连接与鉴权**　支持 `mmdvault://connect` 远程连接码一键导入远端地址、令牌与节点信息；内置账号密码与 API Token 鉴权，桌面端持久化跨源登录会话、通过本地代理转发远端请求，并在本机默认端口被占用时自动回退空闲临时端口。

## 工具对齐与 AI 协作

- **PE & Blender 工具插件对齐**　自动探测本机 PmxEditor（本体、`_plugin`、`_data`、`PmxAgent` 与配置文件）及多版本 Blender（`scripts/addons`、4.2+/5.x `extensions/user_default` 与可选用户配置），经 BLAKE3 CAS 去重并压缩打包增量入库到 NAS。上传与对齐下载均支持端到端取消，已归档套件支持 `rN → rN+1` 增量更新；新电脑可先预览文件差异，覆盖前自动备份并一键对齐。
- **AI 技能库与原生 URL MCP**　通过 SQLite FTS5 + CAS 托管技能包与历史经验，内置 `/mcp`（及 `/api/mcp`）Streamable HTTP 接口（**30 个工具**，涵盖技能、经验、仓库、镜像、工具套件及制作工程与版本管理工具 `list_projects` / `get_project` / `upsert_project_reference` / `compare_project_revisions` / `manage_project_version`）供外部 AI 助手直接接入；支持 1–5 星质量评分（区分 `ai` / `human`、`needsIteration` 待迭代预警）、紧凑近期更新动态（`GET /api/v2/skills/updates` / `list_skill_updates`）以及带乐观并发校验与伴随文件无损保留的安全 AI 技能迭代（`iterate_skill`）。桌面端自动同步并按目标落盘到 `.agents/skills`、`.claude/skills`、`.codex/skills` 或 `.cursor/skills`。

## Windows 桌面端

### 下载预编译安装包（推荐）

前往 GitHub Releases [`desktop-latest`](https://github.com/AiMiDi/MMD-Vault/releases/tag/desktop-latest) 下载 Windows x64 构建产物（含 NSIS 安装包、MSI 安装包与便携 ZIP，附 `SHA256SUMS.txt` 和 `release-meta.json`），也可在 NAS 网页右上角「下载客户端」面板获取。

客户端内置一键原地自升级：支持 NSIS 安装版（以 `/P /UPDATE` 被动升级并写入 `last-update.log` 诊断日志）与便携版，优先直拉静态 CDN 的 `release-meta.json` 清单（不受 GitHub API 匿名限流影响），安装前强制校验 SHA-256。

### 从源码构建

装好 Node.js 22、Rust 1.90+ 和 Visual Studio 的 C++ 桌面开发工具。在仓库根目录打开 PowerShell，把两个示例路径换成自己的工程目录和版本库目录。

```powershell
npm ci
.\src-tauri\launch-desktop.ps1 -Rebuild -WorkspaceRoot D:\MMD -VaultRoot D:\Vault
```

## ARM64 NAS

把 [docker-compose.ghcr.yml](docker-compose.ghcr.yml) 放到 NAS 的项目目录，在该目录运行以下命令。

```sh
export MODEL_VAULT_IMAGE=ghcr.io/aimidi/mmd-vault:latest
docker compose -f docker-compose.ghcr.yml up -d
```

在局域网打开 `http://<NAS-IP>:17420`。默认策略为局域网直连免登、经反向代理或公网访问强制鉴权；首次开放公网前，可在网页右上角设置管理员密码与 API Token（也可通过环境变量配置）。如何挂载已有模型目录、配置令牌和更新镜像，见[部署指南](docs/nas-docker-deploy.md#2-用-compose-部署和更新)。

[构建与测试](docs/development.md) · [MIT](Cargo.toml)
