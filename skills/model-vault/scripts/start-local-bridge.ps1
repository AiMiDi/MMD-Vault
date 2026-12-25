<#
.SYNOPSIS
    启动本地 Model Vault 桥接服务（vault-server.exe），用于本地 F:\blender 编辑并增量同步至 ARM64 NAS。
.DESCRIPTION
    默认只读挂载工作区 F:\blender，使用本地缓存仓库 F:\blender\model-manager\.vault，
    监听 127.0.0.1:17420。若本机 17420 已在运行，直接报告健康状态而不重复启动。
.EXAMPLE
    .\start-local-bridge.ps1 -Background
.EXAMPLE
    .\start-local-bridge.ps1 -Port 17420 -NasUrl "http://192.168.31.77:17420"
#>
[CmdletBinding()]
param(
    [string]$HostAddr = "127.0.0.1",
    [int]$Port = 17420,
    [string]$WorkspaceRoot = "F:\blender",
    [string]$VaultRoot = "F:\blender\model-manager\.vault",
    [string]$StaticDir = "F:\blender\model-manager\dist",
    [string]$NasUrl = "http://192.168.31.77:17420",
    [string]$ApiToken = "",
    [switch]$Background
)

$ErrorActionPreference = "Stop"

$HealthUrl = "http://$HostAddr`:$Port/api/health"

# 1. 若本地桥接已在运行，直接返回健康状态
try {
    $existing = Invoke-RestMethod -Uri $HealthUrl -TimeoutSec 2 -ErrorAction Stop
    if ($existing -and $existing.ok) {
        Write-Host "[OK] 本地 Model Vault 桥接已在运行: http://$HostAddr`:$Port" -ForegroundColor Green
        Write-Host ("     mode={0} | vault={1} | workspace={2}" -f $existing.mode, $existing.vaultRoot, $existing.workspaceRoot)
        Write-Host ("     默认同步目标 NAS: {0}" -f $NasUrl)
        exit 0
    }
} catch {
    # 未启动，继续拉起
}

# 2. 定位 vault-server.exe（优先 release，回退 debug）
$ProjectRoot = "F:\blender\model-manager"
$Candidates = @(
    (Join-Path $ProjectRoot "target\release\vault-server.exe"),
    (Join-Path $ProjectRoot "target\debug\vault-server.exe")
)
$ServerExe = $null
foreach ($c in $Candidates) {
    if (Test-Path -LiteralPath $c) {
        $ServerExe = $c
        break
    }
}

if (-not $ServerExe) {
    Write-Error ("未找到 vault-server.exe。请先构建：`n  cd {0}`n  cargo build --manifest-path src-tauri/Cargo.toml --bin vault-server" -f $ProjectRoot)
    exit 1
}

if (-not (Test-Path -LiteralPath $VaultRoot)) {
    New-Item -ItemType Directory -Force -Path $VaultRoot | Out-Null
}

# 3. 注入 Python 缩略图侧车路径（如存在）
$PythonExe = "C:\Users\aimidi\miniconda3\python.exe"
if (Test-Path -LiteralPath $PythonExe) {
    $env:MODEL_VAULT_PYTHON_PATH = $PythonExe
}
$PythonDir = Join-Path $ProjectRoot "python"
if (Test-Path -LiteralPath $PythonDir) {
    $env:MODEL_VAULT_PYTHON_DIR = $PythonDir
}
if ($ApiToken) {
    $env:MODEL_VAULT_API_TOKEN = $ApiToken
}

$ArgList = @(
    "--host", $HostAddr,
    "--port", "$Port",
    "--workspace-root", $WorkspaceRoot,
    "--vault-root", $VaultRoot
)
if (Test-Path -LiteralPath $StaticDir) {
    $ArgList += @("--static-dir", $StaticDir)
}

Write-Host ("启动本地 Model Vault 桥接: {0}" -f $ServerExe) -ForegroundColor Cyan
Write-Host ("  监听地址: http://{0}:{1}" -f $HostAddr, $Port)
Write-Host ("  工作区(只读): {0}" -f $WorkspaceRoot)
Write-Host ("  本地仓库: {0}" -f $VaultRoot)
Write-Host ("  NAS 同步目标: {0}" -f $NasUrl)

if ($Background) {
    $LogDir = Join-Path $VaultRoot "logs"
    New-Item -ItemType Directory -Force -Path $LogDir | Out-Null
    $OutLog = Join-Path $LogDir "vault-bridge-stdout.log"
    $ErrLog = Join-Path $LogDir "vault-bridge-stderr.log"

    $proc = Start-Process -FilePath $ServerExe `
        -ArgumentList $ArgList `
        -WorkingDirectory $ProjectRoot `
        -WindowStyle Hidden `
        -RedirectStandardOutput $OutLog `
        -RedirectStandardError $ErrLog `
        -PassThru

    $ready = $false
    for ($i = 0; $i -lt 25; $i++) {
        Start-Sleep -Milliseconds 300
        try {
            $resp = Invoke-RestMethod -Uri $HealthUrl -TimeoutSec 2 -ErrorAction Stop
            if ($resp -and $resp.ok) {
                $ready = $true
                break
            }
        } catch {
            if ($proc.HasExited) { break }
        }
    }

    if ($ready) {
        Write-Host ("[OK] 本地桥接已就绪 (PID={0}): http://{1}:{2}" -f $proc.Id, $HostAddr, $Port) -ForegroundColor Green
        Write-Host ("     日志: {0}" -f $LogDir)
        exit 0
    } else {
        Write-Error ("本地桥接启动超时或异常退出，请查看日志: {0}" -f $ErrLog)
        exit 1
    }
} else {
    & $ServerExe @ArgList
    exit $LASTEXITCODE
}
