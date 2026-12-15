<#
.SYNOPSIS
    Build the Model Manager NAS Docker image for ARM64 (linux/arm64) using Docker Buildx
    and export a portable .tar.gz archive for direct import into any ARM64 NAS UI.

.DESCRIPTION
    Supports Windows PowerShell 5.1 and PowerShell 7+.
    By default, cross-builds a linux/arm64 image on Windows (Docker Desktop / Buildx),
    loads it locally, exports it via `docker save`, and compresses it to `.tar.gz` using
    built-in .NET GZipStream (zero extra tools required).

.EXAMPLE
    # Default: build linux/arm64 and export deploy/out/model-vault-nas-latest-linux-arm64.tar.gz
    .\deploy\build-arm64.ps1

.EXAMPLE
    # Keep uncompressed .tar as well (for NAS UIs that prefer raw .tar)
    .\deploy\build-arm64.ps1 -KeepTar

.EXAMPLE
    # Build and push multi-arch (ARM64 + AMD64) to a private registry
    .\deploy\build-arm64.ps1 -ImageName "ghcr.io/youruser/model-vault-nas" -Tag "v0.1.0" -Platform "linux/arm64,linux/amd64" -Push
#>

[CmdletBinding()]
param(
    [string]$ImageName = "model-vault-nas",
    [string]$Tag = "latest",
    [string]$Platform = "linux/arm64",
    [string]$OutputDir = "",
    [string]$BuilderName = "model-vault-builder",
    [switch]$Push,
    [switch]$NoExport,
    [switch]$KeepTar,
    [switch]$NoCache
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

function Write-Step {
    param([string]$Message)
    Write-Host "`n==> $Message" -ForegroundColor Cyan
}

function Compress-FileToGzip {
    param(
        [Parameter(Mandatory = $true)][string]$SourcePath,
        [Parameter(Mandatory = $true)][string]$DestinationPath
    )

    $inStream = [System.IO.File]::OpenRead($SourcePath)
    try {
        $outStream = [System.IO.File]::Create($DestinationPath)
        try {
            $gzipStream = New-Object System.IO.Compression.GZipStream(
                $outStream,
                [System.IO.Compression.CompressionLevel]::Optimal
            )
            try {
                $inStream.CopyTo($gzipStream)
            }
            finally {
                $gzipStream.Dispose()
            }
        }
        finally {
            $outStream.Dispose()
        }
    }
    finally {
        $inStream.Dispose()
    }
}

$RepoRoot = Split-Path -Parent $PSScriptRoot
$DockerfilePath = Join-Path $RepoRoot "Dockerfile"
if (-not (Test-Path -LiteralPath $DockerfilePath)) {
    throw "Dockerfile not found at: $DockerfilePath"
}

if ([string]::IsNullOrWhiteSpace($OutputDir)) {
    $OutputDir = Join-Path $PSScriptRoot "out"
}

$FullImage = "${ImageName}:${Tag}"
$IsMultiPlatform = $Platform.Contains(",")

if ($IsMultiPlatform -and -not $Push) {
    throw "Multi-platform build ('$Platform') requires -Push because local 'docker load/save' only accepts a single platform. For offline NAS .tar.gz export, use -Platform 'linux/arm64'."
}

Write-Step "Checking Docker & Buildx availability"
$dockerCmd = Get-Command docker -ErrorAction SilentlyContinue
if (-not $dockerCmd) {
    throw "Docker CLI ('docker') was not found on PATH. Please install Docker Desktop (with WSL2) on Windows, or build directly on your ARM64 NAS with 'docker compose up -d --build'."
}

& docker info *> $null
if ($LASTEXITCODE -ne 0) {
    throw "Docker daemon is not running or not reachable. Please start Docker Desktop and try again."
}

& docker buildx version *> $null
if ($LASTEXITCODE -ne 0) {
    throw "Docker Buildx plugin is not available. Please upgrade Docker Desktop or install docker-buildx."
}

Write-Step "Ensuring Buildx builder '$BuilderName' is ready"
$existingBuilder = & docker buildx ls --format "{{.Name}}" 2>$null | Where-Object { $_ -eq $BuilderName -or $_ -eq "${BuilderName}*" }
if ($existingBuilder) {
    & docker buildx use $BuilderName
    if ($LASTEXITCODE -ne 0) { throw "Failed to switch to buildx builder '$BuilderName'." }
}
else {
    & docker buildx create --name $BuilderName --driver docker-container --use
    if ($LASTEXITCODE -ne 0) { throw "Failed to create buildx builder '$BuilderName'." }
}

& docker buildx inspect --bootstrap | Out-Host
if ($LASTEXITCODE -ne 0) {
    throw "Failed to bootstrap buildx builder '$BuilderName'."
}

Write-Step "Building image '$FullImage' for platform '$Platform'"
$buildArgs = @(
    "buildx", "build",
    "--platform", $Platform,
    "--tag", $FullImage,
    "--file", $DockerfilePath
)

if ($NoCache) {
    $buildArgs += "--no-cache"
}

if ($Push) {
    $buildArgs += "--push"
}
else {
    $buildArgs += "--load"
}

$buildArgs += $RepoRoot

Write-Host ("Running: docker " + ($buildArgs -join " ")) -ForegroundColor DarkGray
& docker @buildArgs
if ($LASTEXITCODE -ne 0) {
    throw "docker buildx build failed with exit code $LASTEXITCODE."
}

if ($Push) {
    Write-Host "`n[OK] Multi-arch image pushed successfully: $FullImage ($Platform)" -ForegroundColor Green
    exit 0
}

if ($NoExport) {
    Write-Host "`n[OK] Image built and loaded locally: $FullImage ($Platform)" -ForegroundColor Green
    exit 0
}

Write-Step "Exporting portable image archive via 'docker save'"
if (-not (Test-Path -LiteralPath $OutputDir)) {
    New-Item -ItemType Directory -Path $OutputDir -Force | Out-Null
}

$safeName = ($ImageName -replace '[^a-zA-Z0-9._-]', '_')
$safeTag = ($Tag -replace '[^a-zA-Z0-9._-]', '_')
$safePlatform = ($Platform -replace '[^a-zA-Z0-9._-]', '-')
$BaseFileName = "${safeName}-${safeTag}-${safePlatform}"
$TarPath = Join-Path $OutputDir "${BaseFileName}.tar"
$TarGzPath = Join-Path $OutputDir "${BaseFileName}.tar.gz"

if (Test-Path -LiteralPath $TarPath) { Remove-Item -LiteralPath $TarPath -Force }
if (Test-Path -LiteralPath $TarGzPath) { Remove-Item -LiteralPath $TarGzPath -Force }

& docker save -o $TarPath $FullImage
if ($LASTEXITCODE -ne 0) {
    throw "docker save failed with exit code $LASTEXITCODE."
}

Write-Host "Compressing $TarPath -> $TarGzPath ..." -ForegroundColor DarkGray
Compress-FileToGzip -SourcePath $TarPath -DestinationPath $TarGzPath

if (-not $KeepTar -and (Test-Path -LiteralPath $TarPath)) {
    Remove-Item -LiteralPath $TarPath -Force
}

$gzInfo = Get-Item -LiteralPath $TarGzPath
$sizeMb = [Math]::Round($gzInfo.Length / 1MB, 2)
$sha256 = (Get-FileHash -LiteralPath $TarGzPath -Algorithm SHA256).Hash.ToLowerInvariant()
$shaFile = "${TarGzPath}.sha256"
"$sha256  $($gzInfo.Name)" | Set-Content -LiteralPath $shaFile -Encoding Ascii

Write-Host "`n======================================================================" -ForegroundColor Green
Write-Host " ARM64 NAS Docker image exported successfully!" -ForegroundColor Green
Write-Host "======================================================================" -ForegroundColor Green
Write-Host " Image Tag : $FullImage"
Write-Host " Platform  : $Platform"
Write-Host " Archive   : $TarGzPath ($sizeMb MB)"
if ($KeepTar) {
    $tarSizeMb = [Math]::Round((Get-Item -LiteralPath $TarPath).Length / 1MB, 2)
    Write-Host " Raw TAR   : $TarPath ($tarSizeMb MB)"
}
Write-Host " SHA-256   : $sha256"
Write-Host ""
Write-Host " Next steps on your ARM64 NAS:" -ForegroundColor Yellow
Write-Host "   1. Copy the archive + docker-compose.yml to your NAS."
Write-Host "   2. Import in NAS Docker UI (群晖 Container Manager / 威联通 / 飞牛 / 极空间),"
Write-Host "      OR run via SSH:"
Write-Host "        docker load -i $($gzInfo.Name)"
Write-Host "        docker compose up -d --no-build"
Write-Host ""
