param(
    [Parameter(Mandatory)][string]$Version,
    [Parameter(Mandatory)][string]$MsiPath,
    [string]$OutDir = "packaging\winget"
)

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot
Push-Location $RepoRoot

try {
    $CleanVer = $Version.TrimStart('v')
    if (-not (Test-Path $MsiPath)) {
        throw "MSI file not found: $MsiPath"
    }
    $Sha256 = (Get-FileHash -Algorithm SHA256 $MsiPath).Hash.ToUpperInvariant()
    $Today = Get-Date -Format "yyyy-MM-dd"
    $TemplateDir = Join-Path $RepoRoot "packaging\winget"

    $TargetDir = if ([System.IO.Path]::IsPathRooted($OutDir)) {
        $OutDir
    } else {
        Join-Path $RepoRoot $OutDir
    }
    New-Item -ItemType Directory -Force -Path $TargetDir | Out-Null

    $Files = @(
        "ahmray94.SnappyExplorer.yaml",
        "ahmray94.SnappyExplorer.installer.yaml",
        "ahmray94.SnappyExplorer.locale.en-US.yaml"
    )

    foreach ($name in $Files) {
        $src = Join-Path $TemplateDir $name
        $content = Get-Content $src -Raw
        $content = $content -replace '(?m)^PackageVersion:\s*.+$', "PackageVersion: $CleanVer"
        $content = $content -replace '(?m)^ReleaseDate:\s*.+$', "ReleaseDate: $Today"
        $content = $content -replace '(?m)^(\s*InstallerUrl:\s*)https://github\.com/ahmray94/SnappyExplorer/releases/download/v[^/]+/SnappyExplorer-[^/\s]+-x64\.msi\s*$', "`${1}https://github.com/ahmray94/SnappyExplorer/releases/download/v$CleanVer/SnappyExplorer-$CleanVer-x64.msi"
        $content = $content -replace '(?m)^(\s*InstallerSha256:\s*)[0-9A-Fa-f]{64}\s*$', "`${1}$Sha256"
        $content = $content -replace '(?m)^ReleaseNotesUrl:\s*.+$', "ReleaseNotesUrl: https://github.com/ahmray94/SnappyExplorer/releases/tag/v$CleanVer"

        $dst = Join-Path $TargetDir $name
        [System.IO.File]::WriteAllText($dst, $content.TrimEnd() + "`n", (New-Object System.Text.UTF8Encoding($false)))
        Write-Host "Generated $dst (v$CleanVer, SHA256 $Sha256)"
    }
} finally {
    Pop-Location
}
