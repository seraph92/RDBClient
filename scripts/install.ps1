# Windows 환경에서 RDBClient를 설치하는 PowerShell 스크립트

param(
    [string]$InstallDir = "$env:LOCALAPPDATA\Programs\RDBClient",
    [switch]$FromRelease,
    [string]$Version = "latest"
)

$ErrorActionPreference = "Stop"
$Repo = "seraph92/RDBClient"
$BinName = "rdbclient.exe"

function Get-TargetTriple {
    $arch = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture
    switch ($arch.ToString()) {
        "X64"   { return "x86_64-pc-windows-msvc" }
        "Arm64" { return "aarch64-pc-windows-msvc" }
        default { throw "Unsupported Windows architecture: $arch" }
    }
}

$ScriptPath = $MyInvocation.MyCommand.Path
$ProjectRoot = ""
$CargoToml = ""
if (-not [string]::IsNullOrEmpty($ScriptPath)) {
    $ScriptDir = Split-Path -Parent $ScriptPath
    $ProjectRoot = Split-Path -Parent $ScriptDir
    $CargoToml = Join-Path $ProjectRoot "Cargo.toml"
}

if (-not (Test-Path $InstallDir)) {
    New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null
}

if (-not $FromRelease -and $CargoToml -and (Test-Path $CargoToml) -and (Get-Command cargo -ErrorAction SilentlyContinue)) {
    Write-Host "Building rdbclient from local source ($ProjectRoot)..."
    Push-Location $ProjectRoot
    try {
        cargo build --release
        if ($LASTEXITCODE -ne 0) { throw "cargo build --release failed." }
    } finally {
        Pop-Location
    }
    $SrcExe = Join-Path $ProjectRoot "target\release\$BinName"
    Copy-Item -Path $SrcExe -Destination (Join-Path $InstallDir $BinName) -Force
} else {
    $Target = Get-TargetTriple
    $Archive = "rdbclient-$Target.zip"
    if ($Version -eq "latest") {
        $Url = "https://github.com/$Repo/releases/latest/download/$Archive"
    } else {
        $Url = "https://github.com/$Repo/releases/download/$Version/$Archive"
    }

    $TmpDir = Join-Path ([System.IO.Path]::GetTempPath()) ("rdbclient_install_" + [Guid]::NewGuid().ToString("N"))
    New-Item -ItemType Directory -Path $TmpDir -Force | Out-Null
    try {
        $ZipPath = Join-Path $TmpDir $Archive
        Write-Host "Downloading $Url ..."
        Invoke-WebRequest -Uri $Url -OutFile $ZipPath -UseBasicParsing
        Expand-Archive -Path $ZipPath -DestinationPath $TmpDir -Force
        $SrcExe = Join-Path $TmpDir $BinName
        if (-not (Test-Path $SrcExe)) {
            throw "$BinName was not found in $Archive"
        }
        Copy-Item -Path $SrcExe -Destination (Join-Path $InstallDir $BinName) -Force
    } finally {
        Remove-Item -Path $TmpDir -Recurse -Force -ErrorAction SilentlyContinue
    }
}

$DestExe = Join-Path $InstallDir $BinName
Write-Host "Installed $BinName -> $DestExe"

$UserPath = [Environment]::GetEnvironmentVariable("Path", "User")
$PathEntries = @()
if ($UserPath) {
    $PathEntries = $UserPath -split ";" | Where-Object { $_ -ne "" }
}

if ($PathEntries -notcontains $InstallDir) {
    $NewPath = ($PathEntries + $InstallDir) -join ";"
    [Environment]::SetEnvironmentVariable("Path", $NewPath, "User")
    $env:Path = "$env:Path;$InstallDir"
    Write-Host "Added $InstallDir to User PATH. Restart your terminal if needed."
}

Write-Host "Run 'rdbclient' to start RDBClient."
