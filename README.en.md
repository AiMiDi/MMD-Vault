# MMD-Vault

[简体中文](README.md) · [Windows](#windows) · [NAS](#arm64-nas) · [CLI / MCP](python/README.md)

An asset library for Blender and MMD. Browse models and stages by thumbnail, save a `.blend` file together with its PMX and textures, and keep turnaround sheets and outfit references with each character.

![The motion player with a running clip selected and the mannequin paused at frame 30](docs/images/motion.png)

Preview a VMD clip on the mannequin. Pause and click **选择 PMX** to resume from the same frame on your model. The browser handles rendering and optional [60 Hz physics](docs/nas-docker-deploy.md#网页预览在哪里运行) on your device.

## Save and retrieve versions

![Save a snapshot locally or on a NAS, download a separate copy, or load files in the browser for playback](docs/images/workflow.en.svg)

Scanning indexes files in place. Take a snapshot before and after adjusting skirt physics, then select both versions under **多选对比** to see what changed in the rigid bodies and joints. Download the earlier version as a separate copy to try it again.

<details>
<summary>See a PMX comparison · Stage outfit v1.2 → v1.3</summary>

![The example comparison shows 32 more rigid bodies and two edited textures](docs/images/pmx-diff.png)

</details>

## Windows

Install Node.js 22, Rust 1.90+ and the Visual Studio Desktop development with C++ workload. In PowerShell at the repository root, replace the example paths with your project folder and a separate vault directory.

```powershell
npm ci
.\src-tauri\launch-desktop.ps1 -Rebuild -WorkspaceRoot D:\MMD -VaultRoot D:\Vault
```

## ARM64 NAS

Copy [docker-compose.ghcr.yml](docker-compose.ghcr.yml) to a project directory on the NAS and run these commands there.

```sh
export MODEL_VAULT_IMAGE=ghcr.io/aimidi/mmd-vault:latest
docker compose -f docker-compose.ghcr.yml up -d
```

Open `http://<NAS-IP>:17420` on your LAN. The default configuration has no access token. See [volumes, authentication and updates (中文)](docs/nas-docker-deploy.md#2-用-compose-部署和更新).

[Build and test](docs/development.md) · [MIT](Cargo.toml)
