param(
    [switch]$Harness,
    [switch]$Yolo
)

$ErrorActionPreference = 'Stop'

$RepoDir = $PSScriptRoot
$CargoCmd = Get-Command cargo -ErrorAction SilentlyContinue
if (-not $CargoCmd) {
    $fallback = Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe'
    if (Test-Path $fallback) {
        $CargoBin = $fallback
    } else {
        throw "cargo not found in PATH or $fallback"
    }
} else {
    $CargoBin = $CargoCmd.Source
}

Write-Host "==> Building oh-my-agy (release, zero-dependency Rust)..."
& $CargoBin build --release --manifest-path (Join-Path $RepoDir 'Cargo.toml')
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$Bin = Join-Path $RepoDir 'target\release\oh-my-agy.exe'
if (-not (Test-Path $Bin)) {
    throw "Built binary not found at $Bin"
}

$LocalBin = Join-Path $env:USERPROFILE '.local\bin'
New-Item -ItemType Directory -Force -Path $LocalBin | Out-Null

$UserPath = [Environment]::GetEnvironmentVariable('Path', 'User')
$UserParts = @()
if ($UserPath) { $UserParts = $UserPath -split ';' | Where-Object { $_ } }
$NormalizedLocalBin = $LocalBin.TrimEnd('\', '/').ToLowerInvariant()
$HasInUserPath = $UserParts | Where-Object { $_.TrimEnd('\', '/').ToLowerInvariant() -eq $NormalizedLocalBin }
if (-not $HasInUserPath) {
    $NewUserPath = if ($UserPath) { "$UserPath;$LocalBin" } else { $LocalBin }
    [Environment]::SetEnvironmentVariable('Path', $NewUserPath, 'User')
    Write-Host "+ Added $LocalBin to User PATH"
}
if (-not (($env:PATH -split ';') | Where-Object { $_.TrimEnd('\', '/').ToLowerInvariant() -eq $NormalizedLocalBin })) {
    $env:PATH = "$LocalBin;$env:PATH"
}

$InstallArgs = @('install')
if ($Harness -or $Yolo) {
    $InstallArgs += '--harness'
}

Write-Host "==> Installing binary & configuring Antigravity CLI settings.json..."
& $Bin @InstallArgs
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$AgyCmd = Get-Command agy -ErrorAction SilentlyContinue
if ($AgyCmd) {
    $PluginDir = Join-Path $RepoDir 'plugins\oh-my-agy'
    Write-Host "==> Validating & installing oh-my-agy plugin..."
    & $AgyCmd.Source plugin validate $PluginDir --strict
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

    & $AgyCmd.Source plugin install $PluginDir
    if ($LASTEXITCODE -eq 0) {
        Write-Host "✓ Plugin oh-my-agy installed."
    } else {
        Write-Host "• Plugin install returned non-zero (may already be installed); ensuring enabled..."
        & $AgyCmd.Source plugin enable oh-my-agy
    }
} else {
    Write-Host "• 'agy' binary not found in PATH; skipped plugin install."
}

Write-Host ""
& $Bin preview
Write-Host ""
& $Bin doctor
Write-Host ""
Write-Host "Done! Restart or open 'agy' to see your real-time usage & cost HUD."
