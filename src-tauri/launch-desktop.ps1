<#
.SYNOPSIS
    Launches the standalone Windows Desktop Client (mmd-vault-manager.exe) with embedded Web UI
    and native one-click Blender / PMXEditor / Marvelous Designer / Explorer integration.
.EXAMPLE
    .\launch-desktop.ps1
.EXAMPLE
    .\launch-desktop.ps1 -NasUrl "http://192.168.1.100:17420"
.EXAMPLE
    .\launch-desktop.ps1 -Rebuild
#>
[CmdletBinding()]
param(
    [string]$WorkspaceRoot = "F:\blender",
    [string]$VaultRoot = "F:\blender\model-manager\.vault",
    [string]$NasUrl = "",
    [string]$ApiToken = "",
    [int]$Port = 17420,
    [switch]$Rebuild
)

$ErrorActionPreference = "Stop"

$ProjectRoot = Split-Path -Parent $PSScriptRoot
$ExePath = Join-Path $ProjectRoot "target\release\mmd-vault-manager.exe"

if ($Rebuild -or -not (Test-Path $ExePath)) {
    Write-Host "[MMD Vault Manager] Building standalone Release desktop binary (embedded dist)..." -ForegroundColor Cyan
    Push-Location $ProjectRoot
    try {
        if (-not (Test-Path (Join-Path $ProjectRoot "dist\index.html")) -or $Rebuild) {
            npm run build
            if ($LASTEXITCODE -ne 0) { throw "Frontend npm run build failed." }
        }
        cargo build --release --manifest-path src-tauri/Cargo.toml --features custom-protocol --bin mmd-vault-manager
        if ($LASTEXITCODE -ne 0) { throw "Cargo release build failed." }
    }
    finally {
        Pop-Location
    }
}

if (-not (Test-Path $ExePath)) {
    throw "Desktop binary not found at: $ExePath"
}

$env:MODEL_VAULT_PORT = "$Port"
if ($NasUrl.Trim().Length -gt 0) {
    $env:MODEL_VAULT_REMOTE_URL = $NasUrl.Trim()
}
if ($ApiToken.Trim().Length -gt 0) {
    $env:MODEL_VAULT_REMOTE_TOKEN = $ApiToken.Trim()
}

$ArgList = @(
    "--workspace-root", $WorkspaceRoot,
    "--vault-root", $VaultRoot
)

Write-Host "[MMD Vault Manager] Starting desktop client..." -ForegroundColor Green
Write-Host "  Executable : $ExePath"
Write-Host "  Workspace  : $WorkspaceRoot (read-only scan)"
Write-Host "  Vault Root : $VaultRoot"
Write-Host "  Local API  : http://127.0.0.1:$Port"
if ($NasUrl.Trim().Length -gt 0) {
    Write-Host "  NAS Remote : $NasUrl"
}

Start-Process -FilePath $ExePath -ArgumentList $ArgList -WorkingDirectory $ProjectRoot
