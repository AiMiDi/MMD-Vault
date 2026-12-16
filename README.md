# MMD-Vault

[English](README.en.md) · [Windows](#windows-桌面端) · [NAS 部署](docs/nas-docker-deploy.md#2-用-compose-部署和更新) · [CLI / MCP](python/README.md)

Blender 和 MMD 的资产库。按封面找模型和场景，按角色整理三视图和设定稿。保存快照时，`.blend`、PMX 和贴图一起归档。

![动作音频界面，左侧选择跑步片段，右侧用木偶预览第 30 帧](docs/images/motion.png)

在「动作音频」里先用木偶挑一段 VMD，再暂停，点「选择 PMX」换上自己的模型，从同一帧继续播放。浏览器在本机完成渲染，也能开启 [60 Hz 物理演算](docs/nas-docker-deploy.md#网页预览在哪里运行)查看头发和裙摆的摆动。

## 保存和取回版本

![工程目录保存快照到本机或 NAS，旧版可以下载为副本，浏览器按需读取文件](docs/images/workflow.svg)

扫描只建索引，原文件留在原处。比如重做裙摆物理，可以在修改前后各存一份快照。点「多选对比」，勾选这两版，就能查到改了哪些刚体和关节。下载旧版会得到一份独立副本。

<details>
<summary>查看对比示例 · 夏季演出服 v1.2 → v1.3</summary>

![PMX 版本差异界面，示例中增加了 32 个刚体，修改了两张贴图](docs/images/pmx-diff.png)

</details>

## Windows 桌面端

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

在局域网打开 `http://<NAS-IP>:17420`。默认未设置访问令牌。如何挂载已有模型目录、设置令牌和更新镜像，见[部署指南](docs/nas-docker-deploy.md#2-用-compose-部署和更新)。

[构建与测试](docs/development.md) · [MIT](Cargo.toml)
