param(
    [string]$Repo = "tom-all/chair_game",
    [string]$Tag = "playtest",
    [string]$AssetName = "chair_game-windows.zip",
    [string]$InstallDir = (Join-Path $env:LOCALAPPDATA "chair_game"),
    [Parameter(ValueFromRemainingArguments = $true)]
    [string[]]$GameArgs
)

$ErrorActionPreference = "Stop"

# Ensure TLS 1.2+ on older Windows PowerShell 5.1 installs
[Net.ServicePointManager]::SecurityProtocol = [Net.SecurityProtocolType]::Tls12

$ExePath = Join-Path $InstallDir "chair_game.exe"
$VersionFile = Join-Path $InstallDir "version.txt"
$Headers = @{ "User-Agent" = "chair_game-launcher" }
$ReleaseUrl = "https://api.github.com/repos/$Repo/releases/tags/$Tag"

New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null

$LocalVersion = ""
if (Test-Path $VersionFile) {
    $LocalVersion = (Get-Content $VersionFile -Raw).Trim()
}

try {
    Write-Host "Checking for updates from $Repo ($Tag)..." -ForegroundColor Cyan
    $Release = Invoke-RestMethod -Uri $ReleaseUrl -Headers $Headers -TimeoutSec 15
    $Asset = $Release.assets | Where-Object { $_.name -eq $AssetName } | Select-Object -First 1

    if (-not $Asset) {
        throw "Release '$Tag' does not contain '$AssetName' yet."
    }

    # Combine asset ID and updated timestamp so overwritten rolling releases always trigger an update.
    $RemoteVersion = "$($Asset.id)-$($Asset.updated_at)"

    if (($LocalVersion -ne $RemoteVersion) -or (-not (Test-Path $ExePath))) {
        Write-Host "Downloading $($Release.name)..." -ForegroundColor Green
        $TempZip = Join-Path $env:TEMP "chair_game-update.zip"
        $TempExtract = Join-Path $env:TEMP "chair_game-extract"

        if (Test-Path $TempZip) { Remove-Item -Force $TempZip }
        if (Test-Path $TempExtract) { Remove-Item -Recurse -Force $TempExtract }

        Invoke-WebRequest -Uri $Asset.browser_download_url -Headers $Headers -OutFile $TempZip -UseBasicParsing

        Write-Host "Extracting to $InstallDir..." -ForegroundColor Cyan
        Expand-Archive -Path $TempZip -DestinationPath $TempExtract -Force

        $OldAssets = Join-Path $InstallDir "assets"
        if (Test-Path $OldAssets) {
            Remove-Item -Recurse -Force $OldAssets
        }

        Copy-Item -Path (Join-Path $TempExtract "*") -Destination $InstallDir -Recurse -Force
        Set-Content -Path $VersionFile -Value $RemoteVersion -NoNewline

        Remove-Item -Force $TempZip -ErrorAction SilentlyContinue
        Remove-Item -Recurse -Force $TempExtract -ErrorAction SilentlyContinue

        Write-Host "Updated to $($Release.name)." -ForegroundColor Green
    } else {
        Write-Host "Already up to date: $($Release.name)" -ForegroundColor Green
    }
} catch {
    if (Test-Path $ExePath) {
        Write-Warning "Could not check for updates: $($_.Exception.Message)"
        Write-Warning "Launching existing local build instead."
    } else {
        Write-Error "Failed to download game build: $($_.Exception.Message)"
        exit 1
    }
}

Write-Host "Starting chair_game.exe..." -ForegroundColor Cyan
Push-Location $InstallDir
try {
    if ($GameArgs -and $GameArgs.Count -gt 0) {
        & $ExePath @GameArgs
    } else {
        & $ExePath
    }
} finally {
    Pop-Location
}
