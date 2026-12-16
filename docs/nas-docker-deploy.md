# ARM64 NAS Docker 部署与本地编辑联动指南

本指南说明如何在 **ARM64（`linux/arm64`）NAS**（同时兼容 `linux/amd64`）上以 **纯 Docker 容器** 运行 **3D 角色模型版本管理器（`mmd-vault`）**，并推荐搭配 **「本地 `F:\blender` 高速编辑 + ARM64 NAS 历史仓库」** 工作流。

> **镜像特性**：多阶段构建 + Cargo 依赖预编译缓存层，零 GTK / WebKit2GTK / OpenSSL / Blender 桌面依赖；支持 **GitHub Actions 云端原生 ARM64 零编译自动发版**（最省事，极空间 10 秒 pull 更新），也支持国内网络直接在 4 GB 内存 ARM64 NAS 本地编译；容器内集成 Rust 无头后端 `vault-server`、React Web UI、BLAKE3 + Zstd 去重内容寻址存储（CAS）、网页客户端预览，以及可供 AI Agent 调用的 REST/MCP 接口。

### 网页预览在哪里运行

- **模型**　点开卡片的「3D 预览」，浏览器按版本清单取回 PMX 和用到的贴图。Web Worker 解析几何与材质、对比顶点及权重，WebGL 2 负责绘制。单个 PMX 上限 256 MiB，比较两个版本会分别下载文件。Blend 工程请在本机桌面端打开。
- **动作**　在「动作音频」中选包，浏览器只读取当前片段。时间轴使用 VMD 的 30 帧制，播放时每半帧采样一次，右下角显示实际绘制帧率。木偶近似预览主骨骼和足部 IK，VPD 显示静态姿势。单个动作文件上限 64 MiB。
- **换模型**　「选择 PMX」可搜索库中模型，或选本机文件夹一起读取 PMX 与贴图。本机文件不会上传。下拉框可切换同一版本内的 PMX。左右拖动旋转，上下拖动调整高度。单个 PMX 上限 256 MiB，单张贴图上限 64 MiB。
- **物理演算**　选择 PMX 后按需开启，默认关闭。浏览器按需加载随应用分发的 babylon-mmd 与单线程 Bullet WebAssembly，使用模型已有的刚体和关节。骨骼、IK 和物理按动作时间每秒同步计算 60 次。首尾姿势兼容的循环片段跨边界插值并保留物理状态。暂停时同步停止，回退、长距离跳转或不连续的循环会重新预热。支持手动重置。骨骼和表情按名称匹配，不支持 MME、镜头和软体模拟，物理结果与原生 MMD 可能有差异。
- **流畅**　大型 PMX 默认在播放时简化部分网格并关闭描边。暂停或关闭「流畅」会恢复原始网格和描边。此选项不改变刚体、关节、物理频率或磁盘文件。实际绘制帧率取决于客户端和模型复杂度。
- **音频**　在「音频与轨道」中选择 WAV 才读取波形，单文件上限 256 MiB。网页按文件名推荐配对，采纳前请试听确认。
- **封面**　「设为封面」和「标为待补」只保存在当前浏览器。重置可恢复默认图。上传或清除图片才会修改仓库中的封面。

NAS 仍负责查询索引、权限校验、读取和解压文件。新服务的 `/api/v2/capabilities` 返回 `clientPreviewOnly: true`，轨道列表仅读元数据。无头模式下，旧的 3D 预览、批量缩略图、WAV 分析和音频配对预览接口均返回 HTTP 403。浏览器不支持本地计算时会提示错误，不会交给 NAS 代算。升级时应同步更新前端和后端，刷新已打开的旧网页。旧服务未声明此能力时，新网页改读版本清单，旧服务本身仍可接受其他客户端的旧请求。

---

## 1. 推荐架构：本地 `F:\blender` 编辑 + ARM64 NAS 历史仓库

直接在 SMB 网络盘上用 Blender / PmxEditor 打开数百 MB 的工程或频繁读写缓存容易卡顿，而把海量历史版本全堆在 PC 系统盘又会快速占满空间。推荐采用如下分离架构：

```text
┌─────────────────────────────────────────────┐       局域网 HTTP (BLAKE3 增量去重)        ┌──────────────────────────────────────────────┐
│  Windows PC（高速本地编辑端）                 │ ──────────────────────────────────────▶ │  ARM64 NAS（纯 Docker 历史仓库，7×24 在线）    │
│  • F:\blender 本地 SSD 流畅编辑 .blend/.pmx  │                                         │  • 容器：model-vault-nas (:17420)             │
│  • Blender / PmxEditor / Marvelous Designer │ ◀────────────────────────────────────── │  • Web UI：http://<NAS-IP>:17420             │
│  • 桌面端创建快照后自动去重推送至 NAS         │       按需拉取历史版本并安全回滚           │  • /data/vault：SQLite WAL + BLAKE3/Zstd CAS │
└─────────────────────────────────────────────┘                                         │  • /data/models（可选只读）：NAS 原文件扫描   │
                                                                                        └──────────────────────┬───────────────────────┘
                                                                                                               │ HTTP + 可选 Token
                                                                                        ┌──────────────────────▼───────────────────────┐
                                                                                        │  任意设备浏览器 / AI MCP 客户端                │
                                                                                        │  • 手机/平板/PC 浏览版本时间线与 PMX 差异      │
                                                                                        │  • Antigravity / Claude 通过 MCP 查询与管理   │
                                                                                        └──────────────────────────────────────────────┘
```

### 两种部署用法

| 用法 | 适用场景 | 是否需要挂载 `/data/models` |
| --- | --- | --- |
| **首选：本地编辑 + NAS 历史仓库** | 平时在 Windows PC `F:\blender` 改模型，把所有历史快照增量去重推送到 NAS 永久归档；随时用浏览器打开 `http://<NAS-IP>:17420` 查阅版本、对比 PMX 骨骼/刚体变化、下载历史贴图和导出发布包。 | 可选（保留空目录或注释掉即可） |
| **纯 NAS 网页管理模式** | 模型文件本身就存放在 NAS 共享目录中，希望容器只读扫描 NAS 目录并生成去重版本。封面可在桌面端制作后上传。 | 需要，以 `:ro` 只读方式挂载 NAS 模型目录到 `/data/models` |

> **纯 NAS 网页模式说明**：在 Linux Docker 环境下打开 `http://<NAS-IP>:17420` 时，底部工具栏会自动识别为 **`NAS 网页模式`**——无法在容器里启动桌面版 Blender/PmxEditor/MD 的按钮会自动置灰并给出提示，「打开目录」按钮会优雅切换为「复制路径」，避免出现无意义的报错。

---

## 2. GitHub Actions 自动构建 + 极空间 10 秒零编译更新（最省事推荐）

如果不想在 4 GB 内存的 ARM64 NAS（如极空间 Z2Pro RK3568）上耗时编译 Rust，强烈推荐使用本项目自带的 GitHub Actions 流水线 `.github/workflows/docker-arm64.yml`：

- **云端原生 ARM64 免费构建**：直接运行在 GitHub 原生 ARM64 Runner（`ubuntu-24.04-arm`，4 vCPU / 16 GB 内存，无 QEMU 模拟开销），结合 `Dockerfile` 内置的 **Cargo 依赖预编译缓存层** + `type=gha` 构建缓存，首次构建完成后，后续改代码重新出包仅需约 1 分钟！
- **自动发布到 GHCR**：每次 `git push origin main` 或打版本标签 `v*`（也可在 Actions 页面手动点击 `Run workflow`），自动推送 `linux/arm64` 镜像到：
  - `ghcr.io/<你的全小写GitHub用户名>/mmd-vault:latest`（同时附带 `:sha-<短哈希>` 与版本标签）
- **可选同步推送阿里云个人版 ACR**：在 GitHub 仓库 `Settings → Secrets and variables → Actions` 中配置以下 4 个 Secret 后，流水线会自动同时推送一份到阿里云 ACR（未配置时自动跳过，不影响 GHCR）：
  - `ACR_REGISTRY`（例如 `registry.cn-hangzhou.aliyuncs.com`）
  - `ACR_USERNAME`
  - `ACR_PASSWORD`
  - `ACR_IMAGE`（例如 `你的命名空间/mmd-vault`）

### 2.1 国内 ARM64 NAS 零编译拉取镜像地址（公开仓库免登录）

将 GitHub 仓库设为 **Public** 并在 GitHub Packages 中确认 `mmd-vault` 镜像包可见性为 **Public** 后，极空间 Z2Pro 等国内 NAS 可直接通过国内镜像站高速拉取（把 `<owner>` 替换为你的全小写 GitHub 用户名）：

| 拉取方式 | 镜像地址 | 说明 |
| --- | --- | --- |
| **国内镜像（南京大学，实测可用）** | `ghcr.nju.edu.cn/<owner>/mmd-vault:latest` | 国内直连快，公开镜像免登录 |
| **国内镜像（DaoCloud，实测可用）** | `ghcr.m.daocloud.io/<owner>/mmd-vault:latest` | 备选国内高速源，公开镜像免登录 |
| **GitHub 官方源** | `ghcr.io/<owner>/mmd-vault:latest` | 海外或具备代理环境直连 |
| **阿里云 ACR（可选）** | `registry.cn-hangzhou.aliyuncs.com/<ns>/mmd-vault:latest` | 国内稳定直连，亦支持私有镜像 |

### 2.2 极空间 Z2Pro 10 秒零编译启动与更新

NAS 上只需放一份 `docker-compose.ghcr.yml`（**无需上传任何源码**），将里面的镜像地址改成你的地址即可：

```bash
# 方式 1：命令行（通过环境变量指定镜像）
export MODEL_VAULT_IMAGE=ghcr.nju.edu.cn/<owner>/mmd-vault:latest
docker compose -f docker-compose.ghcr.yml pull
docker compose -f docker-compose.ghcr.yml up -d
```

或者直接把 `docker-compose.ghcr.yml` 的 `image:` 行改成固定地址，以后每次 GitHub Actions 构建完成，在极空间 SSH / Portainer / Compose 界面只需点击一次「拉取最新镜像并重建」或执行：

```bash
docker compose -f docker-compose.ghcr.yml pull && docker compose -f docker-compose.ghcr.yml up -d
```

> 持久化目录 `/data/vault` 挂载在宿主机上，更新镜像 **100% 保留所有历史版本、BLAKE3 对象块与设置**，全程约 10 秒完成。

---

## 3. 备选方案 A：直接在极空间 Z2Pro / ARM64 NAS 上源码构建（国内镜像低内存优化）

如果不使用 GitHub Actions、希望直接在 ARM64 NAS 上本地从源码构建，本项目也内置了针对国内网络与 4 GB 内存 ARM64 NAS（如极空间 Z2Pro RK3568，可用内存约 2.4 GB）的专项优化：

### 3.1 内置国内镜像源（均已实测可用）

| 依赖类型 | 默认镜像源（`USE_CN_MIRRORS=true`） | 备选 / 覆盖方式 |
| --- | --- | --- |
| Docker 基础镜像（ARM64） | `docker.1ms.run/library`（毫秒镜像，实测 `node:22-slim` / `rust:1.90-slim-bookworm` / `debian:bookworm-slim` 全支持 `linux/arm64`） | `--build-arg DOCKER_REGISTRY=docker.m.daocloud.io/library`（DaoCloud，已实测 `linux/arm64` 可用）或 `docker.io/library`（海外直连） |
| Debian Bookworm APT | `http://mirrors.aliyun.com/debian` 与 `debian-security`（HTTP 协议，避免 slim 镜像缺少 CA 证书时报错） | 设 `USE_CN_MIRRORS=false` 恢复官方源 |
| NPM 前端依赖 | `https://registry.npmmirror.com` + `NODE_OPTIONS=--max-old-space-size=768` | 使用 `Dockerfile.nas-fast` 可直接跳过 Node/NPM |
| Cargo Rust 依赖 | `sparse+https://rsproxy.cn/index/`（同时写入 `${CARGO_HOME}/config.toml` 与 `/root/.cargo/config.toml`） | 设 `USE_CN_MIRRORS=false` 恢复官方 `crates.io` |

### 3.2 极空间 Z2Pro 两阶段快速构建（推荐 `Dockerfile.nas-fast`）

当目录中已有 PC 编译好的 `dist/` 静态前端目录时，推荐使用 **`Dockerfile.nas-fast`**——跳过拉取 `node:22-slim` 与 `npm ci`，只拉取 `rust:1.90-slim-bookworm` + `debian:bookworm-slim`，单线程低内存模式（`CARGO_BUILD_JOBS=1`、`codegen-units=4`、`lto=false`、`debug=0`）完成编译：

```bash
cd /<你的存储卷>/Docker/model-manager
mkdir -p vault models

# 1. 使用两阶段 Dockerfile.nas-fast 构建（自动加载 Dockerfile.nas-fast.dockerignore 保留 dist/）
DOCKER_BUILDKIT=1 docker build \
  -f Dockerfile.nas-fast \
  --build-arg DOCKER_REGISTRY=docker.1ms.run/library \
  --build-arg USE_CN_MIRRORS=true \
  --build-arg CARGO_BUILD_JOBS=1 \
  -t model-vault-nas:latest .

# 2. 启动容器（内存限制 512m）
docker rm -f model-vault-nas 2>/dev/null || true
docker run -d \
  --name model-vault-nas \
  --restart unless-stopped \
  --memory 512m \
  -p 17420:17420 \
  -e TZ=Asia/Shanghai \
  -v "/<你的存储卷>/Docker/model-manager/vault:/data/vault" \
  -v "/<你的存储卷>/Docker/model-manager/models:/data/models:ro" \
  model-vault-nas:latest
```

也可以直接使用 `docker compose`：

```bash
# 两阶段极速构建（复用预编译 dist/，跳过 Node/NPM，4GB NAS 推荐）
MODEL_VAULT_DOCKERFILE=Dockerfile.nas-fast docker compose up -d --build

# 或完整三阶段构建（自动编译前端 + 后端）
docker compose up -d --build
```

> 若 `docker.1ms.run/library` 偶发限流，只需切换备选源重试：
> ```bash
> DOCKER_REGISTRY=docker.m.daocloud.io/library MODEL_VAULT_DOCKERFILE=Dockerfile.nas-fast docker compose up -d --build
> ```

### 3.3 验证服务健康状态

```bash
docker compose ps
curl -s http://127.0.0.1:17420/api/health
```

正常会返回类似如下 JSON（确认 `"ok": true` 与 `"mode": "docker"`）：

```json
{
  "ok": true,
  "version": "0.1.0",
  "platform": "linux",
  "arch": "aarch64",
  "mode": "docker",
  "canLaunchDesktopApps": false,
  "authRequired": false,
  "vaultRoot": "/data/vault",
  "workspaceRoot": "/data/models"
}
```

随后在局域网任意电脑/平板浏览器访问：

```text
http://<NAS-IP>:17420
```

---

## 4. 备选方案 B：在 Windows PC 交叉构建 ARM64 镜像并离线导入 NAS

如果你的 ARM64 NAS 内存较小且不便联网拉取镜像，可以在安装了 **Docker Desktop（启用 WSL2）** 的 Windows PC 上一键交叉构建 `linux/arm64` 镜像并导出 `.tar.gz` 离线包，再导入 NAS 图形界面：

### 步骤 1：在 Windows PC 构建并导出 `.tar.gz`

```powershell
cd F:\blender\model-manager
.\deploy\build-arm64.ps1
```

脚本会自动创建并引导 Docker Buildx 构建器、编译 `linux/arm64` 镜像、执行 `docker save` 并用 .NET 内置 GZip 压缩，最终在 `deploy\out\` 生成：
- `deploy\out\model-vault-nas-latest-linux-arm64.tar.gz`
- `deploy\out\model-vault-nas-latest-linux-arm64.tar.gz.sha256`

常用可选参数：
- **同时保留未压缩 `.tar`**（部分 NAS 网页导入界面只认 `.tar`）：
  ```powershell
  .\deploy\build-arm64.ps1 -KeepTar
  ```
- **推送双架构（ARM64 + AMD64）到私有仓库 / GHCR**：
  ```powershell
  .\deploy\build-arm64.ps1 -ImageName "ghcr.io/<owner>/mmd-vault" -Tag "v0.1.0" -Platform "linux/arm64,linux/amd64" -Push
  ```

> 在 Linux / macOS 电脑上也可使用对应的 Shell 脚本 `./deploy/build-arm64.sh`（支持 `--keep-tar`、`--platform`、`--push` 等相同参数）。

### 步骤 2：导入镜像到 ARM64 NAS 并启动

- **通用 SSH 命令行**：
  ```bash
  docker load -i model-vault-nas-latest-linux-arm64.tar.gz
  mkdir -p data/vault data/models
  docker compose up -d --no-build
  ```
- **群晖（Container Manager）/ 威联通（Container Station）/ 飞牛 fnOS / 极空间 / Portainer**：
  1. 在 NAS Docker 管理界面「镜像 → 本地导入」导入 `.tar.gz` 或 `.tar`（镜像名为 `model-vault-nas:latest`）。
  2. 在 Compose / Stack 中粘贴 `docker-compose.yml`（移除 `build:` 块）即可启动；或使用图形向导配置端口 `17420:17420`、挂载 `/data/vault` 与可选 `/data/models:ro`、环境变量 `TZ=Asia/Shanghai`。

---

## 5. 在 Windows 桌面端配置「NAS 远程历史仓库」实现去重同步

当 ARM64 NAS 容器成功运行在 `http://<NAS-IP>:17420` 后，在 Windows PC 桌面端（继续以 `F:\blender` 作为高速本地工作区）完成以下 4 步即可启用增量去重同步：

1. 启动 Windows 桌面端模型管理器，点击右上角 **设置** 按钮。
2. 向下滚动到 **「NAS 远程历史仓库 (ARM64 Docker 联动)」** 卡片：
   - **NAS 服务地址**：填写 `http://<你的NAS内网IP>:17420`（例如 `http://192.168.1.100:17420`）。
   - **访问令牌 (可选)**：如果 NAS 容器设置了 `MODEL_VAULT_API_TOKEN`，在此填入相同令牌；未设置则留空。
   - **创建快照后自动推送到 NAS**：建议开启（开启后，「新建版本」弹窗将默认勾选 **保存后同步到 NAS**）。
3. 点击卡片右上角的 **「测试 NAS 连接」**：
   - 连接成功后会显示实测延迟以及远端 NAS 仓库当前的版本数、对象块数和去重节省比例。
4. 点击 **保存设置**。

### 增量去重同步机制说明

- **推送版本到 NAS**：在右侧版本时间线选中任意版本并点击 **「推送 v1.x 到 NAS」**（或在新建版本时勾选 **「保存后同步到 NAS」**），PC 端会执行 Git 风格的去重握手：
  1. 调用 `POST /api/blobs/check` 询问 NAS 哪些 BLAKE3 哈希块已存在；
  2. **仅通过 `PUT /api/blobs/:hash` 上传 NAS 缺失的新增/修改块**（共享贴图只上传和存储 1 份，未改动贴图 **0 字节重复传输**）；
  3. 调用 `POST /api/sync/receive-version` 幂等写入元数据。
- **从 NAS 拉取并恢复历史版本**：PC 端可通过 `POST /api/sync/pull` 按版本 ID 拉取 NAS 上的历史快照（仅下载本地缺失块）；恢复前默认自动创建 `safety-backup` 保护分支快照，防止误覆盖未保存改动。

---

## 6. 将 AI / MCP 客户端连接到 ARM64 NAS

`model_vault_worker.mcp_server` 是零第三方依赖的标准 MCP（JSON-RPC 2.0 stdio）服务，已原生支持指向远程 ARM64 NAS 地址及 `MODEL_VAULT_API_TOKEN` 鉴权。

在 **Antigravity / Claude Desktop / Cursor** 等客户端的 `mcp_config.json` 中加入如下配置（将 `192.168.1.100` 替换为你的 NAS IP）：

```json
{
  "mcpServers": {
    "model-vault-nas": {
      "command": "python",
      "args": ["-m", "model_vault_worker.mcp_server"],
      "env": {
        "PYTHONPATH": "F:\\blender\\model-manager\\python",
        "MODEL_VAULT_API_URL": "http://192.168.1.100:17420",
        "MODEL_VAULT_API_TOKEN": ""
      }
    }
  }
}
```

连接成功后，AI 助手即可直接调用全部 7 个模型管理 MCP 工具：`list_models`、`scan_workspace`、`get_variant_versions`、`create_version_snapshot`、`compare_model_versions`、`generate_preview_thumbnail`、`export_release_package`。

---

## 7. 环境变量与构建参数完整参考

### 7.1 构建参数（`build.args` / `--build-arg`）

| 构建参数 | 默认值 | 说明 |
| --- | --- | --- |
| `DOCKER_REGISTRY` | `docker.1ms.run/library` | 基础镜像加速源前缀（备选 `docker.m.daocloud.io/library`；GitHub Actions 自动覆盖为 `docker.io/library`） |
| `USE_CN_MIRRORS` | `true` | `true` 时切换阿里云 APT、npmmirror NPM、rsproxy.cn Cargo 稀疏索引（GitHub Actions 自动覆盖为 `false`） |
| `CARGO_BUILD_JOBS` | `1` | Rust 并行编译任务数（4 GB RAM ARM64 NAS 推荐 `1`；GitHub Actions 自动覆盖为 `4`） |

### 7.2 运行时环境变量

| 环境变量 | 容器默认值 | 说明 |
| --- | --- | --- |
| `MODEL_VAULT_HOST` | `0.0.0.0` | HTTP 监听地址（容器内保持 `0.0.0.0`） |
| `MODEL_VAULT_PORT` | `17420` | HTTP 服务端口（Web UI + REST API + Sync + MCP） |
| `MODEL_VAULT_VAULT_ROOT` | `/data/vault` | SQLite 数据库 + BLAKE3/Zstd CAS 对象仓 + 缓存目录（兼容别名 `MODEL_VAULT_ROOT`） |
| `MODEL_VAULT_WORKSPACE_ROOT` | `/data/models` | 可选工作区根目录（兼容别名 `MODEL_VAULT_WORKSPACE`） |
| `MODEL_VAULT_STATIC_DIR` | `/app/dist` | 内置 React Web UI 静态目录 |
| `MODEL_VAULT_PYTHON_PATH` | `/usr/bin/python3` | Python 解释器路径。NAS 模式禁用批量缩略图生成。 |
| `MODEL_VAULT_PYTHON_DIR` | `/app/python` | `model_vault_worker` 模块根目录 |
| `MODEL_VAULT_SQLITE_JOURNAL` | `WAL` | SQLite 日志模式：`WAL`（NAS 本地磁盘挂载推荐，高性能）或 `DELETE`（仅跨 SMB/NFS 网络盘直接挂载 SQLite 时使用） |
| `MODEL_VAULT_API_TOKEN` | *(空)* | 可选接口访问令牌；非空时除 `/api/health` 外的所有 `/api/*` 请求均需鉴权 |
| `TZ` | `Asia/Shanghai` | 容器时区 |
| `RUST_LOG` | `info` | 后端日志级别（`error` / `warn` / `info` / `debug`） |

---

## 8. 数据备份、迁移与常见问题

### 8.1 如何备份或迁移 NAS 历史仓库？
整个历史仓库完全自包含于宿主机持久化卷目录内（包含 `vault.db` 和 `objects/<h0..2>/<h2..4>/*`）：
1. 建议先执行 `docker compose stop`（确保 SQLite WAL 刷盘完整）；
2. 将整个 `vault` 目录拷贝或用 NAS 快照备份到另一块硬盘或新 NAS；
3. 启动容器后，在 Web UI **设置 → 校验仓库完整性** 中一键重新校验全部 BLAKE3 块。

### 8.2 若启用了 `MODEL_VAULT_API_TOKEN`，如何在浏览器中访问 Web UI？
- PC 桌面端同步：在「设置 → NAS 远程历史仓库 → 访问令牌」填入即可；
- MCP 客户端：在 `env.MODEL_VAULT_API_TOKEN` 中配置即可；
- 纯浏览器访问开启了令牌的 NAS 页面：前端自动读取 `localStorage.getItem('model_vault_api_token')` 并附带 `X-Vault-Token` 与 `?token=`，在浏览器控制台执行一次 `localStorage.setItem('model_vault_api_token', '你的令牌')` 后刷新即可；家庭局域网内建议留空最省事。

### 8.3 常见问题排查

1. **拉取 `ghcr.nju.edu.cn/<owner>/mmd-vault:latest` 提示 `denied` / `unauthorized`**
   - 首次推送到 GHCR 时，GitHub Packages 偶发默认将新包设为 Private；前往 GitHub 个人主页 → **Packages → `mmd-vault` → Package settings → Change visibility → Public**，设置为公开后即可免登录通过 `ghcr.nju.edu.cn` / `ghcr.m.daocloud.io` 极速拉取。
2. **本地构建出现 `registry-1.docker.io:443: i/o timeout` 或单个加速源超时**
   - 推荐直接改用第 2 节的 GitHub Actions 零编译镜像；若坚持本地构建，切换备选源重试：
     ```bash
     DOCKER_REGISTRY=docker.m.daocloud.io/library MODEL_VAULT_DOCKERFILE=Dockerfile.nas-fast docker compose up -d --build
     ```
3. **使用 `Dockerfile.nas-fast` 时提示 `COPY dist /app/dist: not found`**
   - 确保项目目录下存在预编译好的 `dist/index.html` 且开启 BuildKit（`DOCKER_BUILDKIT=1`），以便自动加载 `Dockerfile.nas-fast.dockerignore`。
4. **容器启动报 SQLite 权限错误（`readonly database` / `Permission denied`）**
   - 检查宿主机挂载的 `vault` 目录权限，确保没有以 `:ro` 只读方式挂载 `/data/vault`；如果启用了 `user: "1000:1000"`，先执行 `chown -R 1000:1000 ./data/vault`。
5. **公网 / 外网安全建议**
   - 强烈建议通过 **Tailscale / ZeroTier / WireGuard VPN** 或带 **HTTPS + 强 `MODEL_VAULT_API_TOKEN`** 的反向代理访问 NAS 服务，切勿将未设令牌的 `17420` 端口直接裸奔映射到公网。
