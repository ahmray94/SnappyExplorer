param(
    [string]$Version = "",
    [switch]$SkipBuild
)

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot
Push-Location $RepoRoot

try {
    if (-not $Version) {
        $cargo = Get-Content "Cargo.toml" -Raw
        if ($cargo -match 'version\s*=\s*"([0-9]+\.[0-9]+\.[0-9]+)"') {
            $Version = $Matches[1]
        } else {
            throw "Could not detect version from Cargo.toml"
        }
    }
    $CleanVersion = $Version.TrimStart('v')
    Write-Host "=== Packaging SnappyExplorer v$CleanVersion (x64) ===" -ForegroundColor Cyan

    if (-not $SkipBuild) {
        Write-Host "1/4 Building optimized release binaries..."
        cargo build --release -p snappy-app -p snappy-index-svc
        if ($LASTEXITCODE -ne 0) { throw "cargo build --release failed" }
    }

    $ExePath = Resolve-Path "target\release\snappy-explorer.exe"
    $SvcExePath = Resolve-Path "target\release\snappy-index-svc.exe"
    $IconPath = Resolve-Path "assets\snappy-explorer.ico"
    $LicensePath = Resolve-Path "LICENSE"
    $LicenseRtf = Resolve-Path "installer\LICENSE.rtf"

    $DistDir = Join-Path $RepoRoot "dist"
    New-Item -ItemType Directory -Force -Path $DistDir | Out-Null

    # 2/4 Build WiX v5 MSI Installer
    Write-Host "2/4 Building Windows Installer (.msi)..."
    $MsiOut = Join-Path $DistDir "SnappyExplorer-$CleanVersion-x64.msi"
    $WixExe = Get-Command wix -ErrorAction SilentlyContinue
    if (-not $WixExe) {
        $WixCandidate = Join-Path $env:USERPROFILE ".dotnet\tools\wix.exe"
        if (Test-Path $WixCandidate) {
            $WixExe = $WixCandidate
        } else {
            throw "WiX CLI not found. Install it with: dotnet tool install --global wix"
        }
    }

    & $WixExe build "installer\SnappyExplorer.wxs" `
        -ext WixToolset.UI.wixext `
        -arch x64 `
        -pdbtype none `
        -d "ProductVersion=$CleanVersion.0" `
        -d "ExePath=$ExePath" `
        -d "SvcExePath=$SvcExePath" `
        -d "IconPath=$IconPath" `
        -d "LicensePath=$LicensePath" `
        -d "LicenseRtf=$LicenseRtf" `
        -o $MsiOut
    if ($LASTEXITCODE -ne 0) { throw "wix build failed" }
    $WixPdb = [System.IO.Path]::ChangeExtension($MsiOut, ".wixpdb")
    if (Test-Path $WixPdb) { Remove-Item -Force $WixPdb }

    # 3/4 Build Portable ZIP Archive
    Write-Host "3/4 Building Portable ZIP package..."
    $StageDir = Join-Path $DistDir "portable-stage"
    if (Test-Path $StageDir) { Remove-Item -Recurse -Force $StageDir }
    New-Item -ItemType Directory -Force -Path $StageDir | Out-Null
    Copy-Item $ExePath (Join-Path $StageDir "snappy-explorer.exe")
    Copy-Item $LicensePath (Join-Path $StageDir "LICENSE")
    Copy-Item "README.md" (Join-Path $StageDir "README.md")
    New-Item -ItemType File -Force -Path (Join-Path $StageDir "portable.flag") | Out-Null

    $ZipOut = Join-Path $DistDir "SnappyExplorer-$CleanVersion-x64-portable.zip"
    if (Test-Path $ZipOut) { Remove-Item -Force $ZipOut }
    Compress-Archive -Path (Join-Path $StageDir "*") -DestinationPath $ZipOut -CompressionLevel Optimal
    Remove-Item -Recurse -Force $StageDir

    # 4/4 Generate SHA256SUMS.txt for GitHub Releases verification
    Write-Host "4/4 Generating SHA256SUMS.txt..."
    $SumsOut = Join-Path $DistDir "SHA256SUMS.txt"
    $Lines = @()
    foreach ($file in @($MsiOut, $ZipOut)) {
        $hash = (Get-FileHash -Algorithm SHA256 $file).Hash.ToLowerInvariant()
        $name = Split-Path -Leaf $file
        $Lines += "$hash  $name"
    }
    $Lines | Set-Content -Path $SumsOut -Encoding UTF8

    Write-Host ""
    Write-Host "Release artifacts ready in $DistDir`:" -ForegroundColor Green
    Get-ChildItem $DistDir | Format-Table Name, @{Label="Size (MB)";Expression={[math]::Round($_.Length/1MB,2)}} -AutoSize
}
finally {
    Pop-Location
}
