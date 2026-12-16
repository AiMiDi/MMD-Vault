# Build and test MMD-Vault

[简体中文首页](../README.md) · [English overview](../README.en.md) · [Python worker and MCP](../python/README.md)

Run these commands from the repository root. Use Node.js 22, Rust 1.90 or later, and Python 3.10 or later for the worker. The Windows desktop build also needs the Visual Studio C++ tools and WebView2.

## Web UI

```sh
npm ci
npm run typecheck
npm test
npm run build
```

For live editing, run `npm run dev` with the API running on port `17420`. Set `VITE_VAULT_PORT` to use a different backend port.

## Windows desktop

Build the web UI first. The release binary embeds the files from `dist/`.

```powershell
cargo build --release -p model-manager --features custom-protocol --bin mmd-vault-manager
```

The executable is `target/release/mmd-vault-manager.exe`. The [launcher](../src-tauri/launch-desktop.ps1) accepts `-WorkspaceRoot`, `-VaultRoot` and an optional `-NasUrl`. Use `-Rebuild` to refresh the embedded UI.

## Server and bulk importer

The server and importer can be built without the desktop feature. The importer runs on the computer that holds the source files.

```sh
cargo check -p model-manager --no-default-features --bin vault-server
cargo build --release -p model-manager --no-default-features --bin vault-importer
```

## Tests

```sh
cargo test --workspace
cargo test -p model-manager --no-default-features
cargo test --manifest-path crates/libmmd-bridge/Cargo.toml
python -m pip install -e "./python[dev]"
python -m pytest python
```

The optional [libMMD bridge](../crates/libmmd-bridge/Cargo.toml) lives in its own workspace. Its default tests use the Rust stub. The NAS image does not include the native analyzer.
