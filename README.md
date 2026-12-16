<div align="center">

# MMD-Vault

**面向 Blender + PMX / MMD 工作流的 3D 角色资产库、版本仓库与 ARM64 NAS 云端工作台**

[**简体中文**](README.md) · [**English**](README.en.md)

[![ARM64 Docker CI](https://github.com/AiMiDi/MMD-Vault/actions/workflows/docker-arm64.yml/badge.svg)](https://github.com/AiMiDi/MMD-Vault/actions/workflows/docker-arm64.yml)
[![GHCR ARM64](https://img.shields.io/badge/GHCR-linux%2Farm64-2496ED?logo=docker&logoColor=white)](https://github.com/AiMiDi/MMD-Vault/pkgs/container/mmd-vault)
[![Rust 1.90+](https://img.shields.io/badge/Rust-1.90%2B-F74C00?logo=rust&logoColor=white)](Cargo.toml)
[![React 19 + Tauri v2](https://img.shields.io/badge/UI-React%2019%20%2B%20Tauri%20v2-38BDF8?logo=react&logoColor=white)](package.json)
[![MCP 31 Tools](https://img.shields.io/badge/MCP-31%20Tools%20%28Multimodal%29-7C3AED)](python/README.md)
[![License: MIT](https://img.shields.io/badge/License-MIT-22C55E)](Cargo.toml)

</div>

---

**MMD-Vault** 是为个人 3D 角色与 MMD 创作流程打造的本地优先 + ARM64 NAS 联动的资产与版本管理系统。它将 **Eagle 风格的封面优先图库浏览**、**Git 级别的显式分支 / 合并 / 离线版本下载**、**Perforce 风格的个人工作区**、**BLAKE3 + Zstd + M3 分块全局去重仓库**、**浏览器零负载 3D/动作预览**，以及 **31 工具多模态 AI MCP 服务** 整合在单一轻量架构中：

- **本地 SSD 高速编辑 + ARM64 NAS 长期去重归档**：在 Windows 桌面端用 Blender / PmxEditor / Marvelous Designer 流畅编辑本地工程，通过 PC 端预压缩与分块差量并发推送到 ARM64 NAS（如极空间、群晖、威联通、飞牛等 4 GB 内存设备）。
- **零侵入只读扫描**：绝不移动、重命名或改写你的原始工程目录、命名习惯、贴图路径或 Blender SavePoints 历史。

---

## 系统架构

```text
┌──────────────────────────────────────────────────────────┐        HTTPS / LAN HTTP (端口 17420)        ┌────────────────────────────────────────────────────────────┐
│  Windows 桌面端 (mmd-vault-manager.exe · Tauri v2)        │   M3 分块 + PC 端 Zstd 预压缩 + 4 路并发   │  ARM64 NAS Docker (vault-server · linux/arm64)           │
│  • 一键切换「本地库 ↔ NAS 远端库」                          │ ─────────────────────────────────────────▶ │  • 纯 Rust 无头 Axum API + 内置 React 19 Web UI            │
│  • P4 风格个人工作区（获取 / 部分提交 / 暂存架 / 安全释放） │ ◀───────────────────────────────────────── │  • SQLite (WAL) 热索引 + BLAKE3/Zstd/M3 分块冷存储 (CAS)   │
│  • 一键启动 Blender / PmxEditor / MD + SavePoints 导入    │      HTTP Range 206 / ZIP64 离线版本下载    │  • 零 GTK/WebKit/OpenSSL 依赖，512 MB 内存稳定常驻         │
│  • 可选 C++ libMMD 隔离分析器 (mmd-analyzer.exe)          │                                            │  • clientPreviewOnly=true：重算留在浏览器，NAS 零预览负载  │
└──────────────────────────────────────────────────────────┘                                            └─────────────────────────────┬──────────────────────────────┘
                                                                                                                                      │ HTTP + 可选 X-Vault-Token
                                                                                                        ┌─────────────────────────────▼──────────────────────────────┐
                                                                                                        │  任意设备浏览器 & AI Agent MCP 客户端                        │
                                                                                                        │  • WebWorker + WebGL 2：PMX 着色预览、动作播放与物理演算   │
                                                                                                        │  • 31 工具多模态 MCP（含按需无损/确定性读取参考设定图）       │
                                                                                                        └────────────────────────────────────────────────────────────┘
```

---

## 核心特性

### 1. 封面优先资产画廊与多视图工作台
- **七大独立工作区视图**：顶部导航提供 **`资产库`**（内置 **`模型库 / 场景库 / 全部资产`** 独立切换）、**`参考图`**、**`部件衣柜`**、**`动作音频`**、**`换装搭配`**、**`工作区`** 与 **`存储统计`**。
- **封面优先与自定义嵌套分组**：卡片优先展示清晰封面与 `PMX / Blend / 正式版 / 待补图 / SavePoints` 快捷筛选；支持无限层级自定义分组、自定义资产类型标签与批量归类（删除分组绝不删除任何资产或版本）。
- **双封面切换与参考图库**：支持为模型/场景上传并切换 **双封面图（`slot=0 / slot=1`）**；独立 **`参考图`** 模块支持角色三视图、服装/发型/饰品设定图集中管理，内置 **缩放、水平镜像翻转、双图并排对比、胶片缩略条** 的专业灯箱。

### 2. 浏览器本机预览（Web Worker、WebGL 2 和 WebAssembly）
- **PMX 3D 交互预览与对比**：在浏览器 Web Worker 中直接解析 PMX 2.0/2.1 几何、骨骼、刚体与材质（单文件上限 256 MiB），WebGL 2（Three.js）完成 LH→RH 正面朝前转换，提供 **`MMD 卡通（贴图 / Toon / SPA / SPH / 描边）`**、**`贴图标准`** 与 **`素模白模`** 三种着色模式，支持全屏、可折叠材质栏、骨骼/刚体叠加，以及双版本同步相机与拓扑校验的顶点/权重差异热力图。
- **VMD 动作和 VPD 姿势**　在「动作音频」中选一个片段（上限 64 MiB），用木偶快速查看步态、主要骨骼与足部 IK。点「选择 PMX」可以搜索库内角色或读取本机模型文件夹。暂停后换角色可以对比同一帧，支持逐帧、倍速、大屏、旋转和缩放。
- **PMX 物理演算**　选用带动态刚体的 PMX 后，可开启或重置物理。浏览器按需加载 babylon-mmd，用 Bullet 模拟刚体和关节。NAS 负责读取库内文件，骨骼、表情、物理和绘制均在浏览器运行。[本机预览与限制](docs/nas-docker-deploy.md#网页预览在哪里运行)
- **浏览器按需波形与配对**：选中 WAV 音频（上限 256 MiB）后在本地解码绘制波形，配合多轨微秒级偏移（`offsetUs`）与文件名/时长配对推荐，实现精准音画校对。

### 3. Git 级版本管理、显式分支与个人工作区
- **多父节点 DAG 分支图与安全边界**：支持从任意历史节点 **0 字节开销** 创建显式分支或受保护标签（`branch` / `tag`）、基于共同祖先（LCA）的三路合并冲突解决、乐观并发校验（`expectedHeadId` / `409 HEAD_MOVED`）与幂等提交。
- **四个动作严格分离**：浏览历史只读不改磁盘、下载版本输出独立副本（支持 HTTP `Range 206` 断点续传与中文文件名 `ZIP64`，源目录离线仍可完整下载）、恢复到本地默认写入新目录（原地恢复强制先建 `safety-backup` 保护快照）、发布锁定不可变版本。
- **结构化 PMX 差异与 SavePoints 兼容**：纯 Rust 解析 PMX 2.0/2.1 给出顶点、材质、骨骼、刚体、Joint、权重与贴图的精确增删改对照表，并兼容导入 Blender SavePoints 历史快照。
- **Perforce 风格个人工作区**：支持本地托管副本获取、部分文件提交（自动沿用未修改基线）、CAS 持久化暂存架（Shelf）、断网发件箱（Outbox）拓扑续传，以及逐文件哈希核验后的安全本地空间释放。

### 4. BLAKE3 + Zstd + M3/M3G 分块全局去重存储
- **格式感知分块策略**：对 Zstd 压缩 `.blend` 按 RFC 8878 帧边界无损切分（不解压重压）；对未压缩 `.blend` / `.pmx` / `.psd` 使用确定性 Gear-Hash FastCDC + Zstd；对 `.png` / `.jpg` / `.zip` 等已压缩文件零重压整块存储；对 `.vmd` 支持格式感知分段复用。
- **跨角色全局复用与热冷分层**：不同角色、皮肤、分支、动作与音频共享同一内容寻址对象池；支持 SSD 存放 SQLite 热索引 + 缩略图缓存、HDD 存放去重冷数据块；同步推送在 PC 端完成分块与 Zstd 预压缩并通过 `X-Vault-Codec: zstd` 直传，极大减轻 ARM64 NAS 算力压力。

### 5. 部件衣柜、动作音频与换装搭配（L1 → L2 → L3）
- **部件衣柜（M4 / M7）**：只读索引 PMX 与 Blender（`--factory-startup --disable-autoexec`）部件候选，自动过滤刚体/Joint 辅助代理并保留人工分组纠错；支持将工程内 L1 部件一键提取为独立可复用 L2 部件资产。
- **换装搭配与验证装配（M7 / M8 / M9）**：按素体/发型/上衣/下装/套装/鞋/饰品槽位锁定版本，自动执行骨架、贴图路径冲突、几何与动作四维兼容性检查；支持导出无漂移 L2 原件包、纯 Rust 无损 PMX 编解码 L3 装配（可选由独立进程 `mmd-analyzer` 交叉校验）以及 Blender L3 装配与二次重开验证。

### 6. 31 工具多模态 AI MCP 服务
- 内置零第三方依赖的 JSON-RPC 2.0 stdio MCP 服务（`python -m model_vault_worker.mcp_server`），提供全部 **31 个工具**（覆盖资产查询、快照、PMX 差异、分支/下载、个人工作区、存储统计、PMX/VMD 兼容性、部件衣柜、换装装配、自定义分组与参考图库）。
- **KV Cache 友好的两步多模态读图**：先调用轻量级 `list_references` 获取元数据与 `fileId`（零内联 base64），再按需调用 `get_reference_image` 返回标准 MCP `{"type": "image", "data": "...", "mimeType": "..."}` 图像块——自动剥离 EXIF、将透明线稿 PNG 稳定合成到白底并执行确定性编码，相同参数重复调用输出逐字节一致的 base64，最大化命中大模型上下文缓存。

### 7. 可选原生 C++ `libMMD` Rust FFI 桥接
- 独立子包 `crates/libmmd-bridge` 在启用 `--features native-libmmd` 时可静态链接 C++ `libMMD` 构建崩溃隔离的 `mmd-analyzer.exe`（零 Python DLL 依赖），提供 PMX/VMD/PMD/VPD 独立分析、动作兼容性交叉比对与 L3 装配复验。
- 默认构建与 ARM64 NAS Docker 构建**完全不包含** C++ `libMMD`（已由 `.dockerignore` 排除），确保 NAS 与 CI 始终纯 Rust 零 C++ 依赖编译。

---

## 快速开始

### 方式一：ARM64 NAS 零编译 Docker 部署（推荐）

本项目通过 GitHub Actions 原生 ARM64 Runner（`ubuntu-24.04-arm`）自动构建并发布 `linux/arm64` 镜像至 GHCR，NAS 端 10 秒拉取即可运行，无需本地编译：

- **官方镜像**：`ghcr.io/aimidi/mmd-vault:latest`
- **中国大陆镜像加速（免登录直拉）**：`ghcr.nju.edu.cn/aimidi/mmd-vault:latest`

使用预置的零编译编排文件 [docker-compose.ghcr.yml](docker-compose.ghcr.yml)：

```bash
mkdir -p data/vault data/models

# 拉取最新 ARM64 镜像并后台启动（将镜像地址替换为官方源或国内加速源）
export MODEL_VAULT_IMAGE=ghcr.nju.edu.cn/aimidi/mmd-vault:latest
docker compose -f docker-compose.ghcr.yml pull
docker compose -f docker-compose.ghcr.yml up -d

# 验证服务健康与 v2 能力
curl -s http://127.0.0.1:17420/api/health
curl -s http://127.0.0.1:17420/api/v2/capabilities
```

启动后在浏览器访问 `http://<nas-ip>:17420` 即可使用。关于极空间 / 群晖 / 威联通 / 飞牛部署细节、低内存自编译（[Dockerfile.nas-fast](Dockerfile.nas-fast)）、离线 `.tar.gz` 导入脚本（[deploy/build-arm64.ps1](deploy/build-arm64.ps1) / [deploy/build-arm64.sh](deploy/build-arm64.sh)）及鉴权令牌配置，请参阅完整的 [ARM64 NAS Docker 部署指南](docs/nas-docker-deploy.md)。

### 方式二：Windows 独立桌面客户端（`mmd-vault-manager.exe`）

桌面客户端内置前端静态资源，双击即可运行，支持原生一键调用 Blender / PmxEditor / Marvelous Designer，并在顶栏提供 **`本地库 ↔ NAS 库`** 一键直连切换：

```powershell
# 1. 构建前端静态资源
npm ci
npm run build

# 2. 构建嵌入前端的独立 Windows 桌面可执行文件
cargo build --release --manifest-path src-tauri/Cargo.toml --features custom-protocol --bin mmd-vault-manager

# 3. 启动桌面端（也可使用 src-tauri/launch-desktop.ps1 传参启动）
.\src-tauri\launch-desktop.ps1 -NasUrl "http://192.168.1.100:17420"
```

如需从本地 PC 对历史目录执行高吞吐批量入库（本地分块 + Zstd 预压缩 + 4 路并发推送至 NAS），可构建独立命令行导入器 `vault-importer`：

```powershell
cargo build --release --manifest-path src-tauri/Cargo.toml --no-default-features --bin vault-importer
```

### 方式三：连接 AI / MCP 客户端（31 工具）

在 Antigravity、Claude Desktop、Cursor 等支持 MCP 的客户端配置中加入以下配置（无需安装额外 Python 依赖；可选安装 `Pillow` 和 `zstandard` 以启用图像缩放与 `.blend` 缩略图提取）：

```json
{
  "mcpServers": {
    "model-vault": {
      "command": "python",
      "args": ["-m", "model_vault_worker.mcp_server"],
      "env": {
        "PYTHONPATH": "/path/to/MMD-Vault/python",
        "MODEL_VAULT_API_URL": "http://<nas-ip>:17420",
        "MODEL_VAULT_API_TOKEN": ""
      }
    }
  }
}
```

> 若连接本机运行的桌面端或本地 `vault-server`，将 `MODEL_VAULT_API_URL` 设为 `http://127.0.0.1:17420`；若 NAS 未开启令牌保护，留空或删除 `MODEL_VAULT_API_TOKEN`。完整 31 工具列表与 CLI 用法见 [python/README.md](python/README.md)。

---

## 核心环境变量

| 变量名 | 默认值（Docker） | 说明 |
| --- | --- | --- |
| `MODEL_VAULT_HOST` | `0.0.0.0` | HTTP 监听地址（桌面/本地默认 `127.0.0.1`） |
| `MODEL_VAULT_PORT` | `17420` | Web UI、REST API、同步与 MCP 共用端口 |
| `MODEL_VAULT_VAULT_ROOT` | `/data/vault` | SQLite 索引、BLAKE3/Zstd CAS 对象仓、分块库与缓存目录 |
| `MODEL_VAULT_WORKSPACE_ROOT` | `/data/models` | 可选只读模型工作区根目录 |
| `MODEL_VAULT_STATIC_DIR` | `/app/dist` | 内置前端静态文件目录 |
| `MODEL_VAULT_SQLITE_JOURNAL` | `WAL` | SQLite 日志模式（本地盘推荐 `WAL`；跨 SMB/NFS 路径建议 `DELETE`） |
| `MODEL_VAULT_API_TOKEN` | *(空)* | 可选访问令牌；设置后除 `/api/health` 与 `/api/v2/capabilities` 外均需鉴权 |
| `MODEL_VAULT_PYTHON_PATH` | `/usr/bin/python3` | Python 解释器路径 |
| `MODEL_VAULT_PYTHON_DIR` | `/app/python` | `model_vault_worker` 模块目录 |
| `TZ` | `Asia/Shanghai` | 容器时区 |

---

## 从源码构建与验证

**环境要求**：Rust `1.90+`、Node.js `22+`、Python `3.10+`（可选 `Pillow`、`zstandard`、`pytest`）。

```bash
# Rust 工作区全量测试 & 无头 ARM64 服务器编译检查（零 GUI 依赖）
cargo test --workspace
cargo test -p model-manager --no-default-features
cargo check -p model-manager --no-default-features --bin vault-server

# 前端类型检查、Vitest 单元测试与生产打包
npm ci
npm run typecheck
npm test
npm run build

# Python Sidecar 与 31 工具 MCP 测试
cd python && python -m pytest -v

# 可选：独立测试 crates/libmmd-bridge（默认纯 Rust stub，无需 C++ 环境）
cargo test --manifest-path crates/libmmd-bridge/Cargo.toml
```

---

## 仓库结构

```text
MMD-Vault/
├── Cargo.toml                        # Rust 工作区（vault-chunks, vault-core, scanner-pmx, src-tauri）
├── crates/
│   ├── vault-chunks/                 # M3/M3G 格式分类、Gear-Hash FastCDC、RFC 8878 Zstd 帧切分、VMD 分段与基准 CLI
│   ├── vault-core/                   # SQLite 迁移、BLAKE3+Zstd CAS、M1/M2 分支图、M2W 工作区、根追踪 GC
│   ├── scanner-pmx/                  # 纯 Rust PMX 2.0/2.1 无损编解码/差异/部件/L2提取/L3装配、VMD/VPD、WAV 与配对
│   └── libmmd-bridge/                # 可选独立 C++ libMMD Rust FFI 桥接与崩溃隔离 mmd-analyzer（不参与 NAS 镜像）
├── src-tauri/                        # Tauri v2 桌面端 (mmd-vault-manager)、无头服务 (vault-server) 与批量导入器 (vault-importer)
├── src/                              # React 19 + TypeScript + Tailwind v4 + Three.js 前端与浏览器 WebWorker 预览器
├── python/                           # 零依赖 31 工具多模态 MCP 服务器、.blend 缩略图与 Blender M4–M8 只读工作脚本
├── Dockerfile                        # 三阶段多架构镜像（含 Cargo 依赖预编译缓存层与国内加速源支持）
├── Dockerfile.nas-fast               # 两阶段低内存快速镜像（复用预编译 dist/，跳过 Node）
├── docker-compose.ghcr.yml           # ARM64 NAS 零编译极速拉取部署配置（推荐）
├── docker-compose.yml                # ARM64 NAS 本地源码构建编排配置
├── deploy/                           # Buildx 跨平台 ARM64 镜像构建与离线 .tar.gz 导出脚本 (.ps1 / .sh)
├── docs/nas-docker-deploy.md         # 完整 ARM64 NAS 部署、同步与 MCP 接入指南
└── .github/workflows/docker-arm64.yml# GitHub 原生 ubuntu-24.04-arm 自动构建与 GHCR / 可选阿里云 ACR 发布流水线
```

---

## 开源协议

本项目基于 **MIT License** 开源，详见 [Cargo.toml](Cargo.toml)。
