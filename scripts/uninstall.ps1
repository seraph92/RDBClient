# Windows 환경에서 RDBClient를 제거하는 PowerShell 스크립트

param(
    [string]$InstallDir = "$env:LOCALAPPDATA\Programs\RDBClient",
    [switch]$Purge
)

$ErrorActionPreference = "Stop"
$BinName = "rdbclient.exe"
$ExePath = Join-Path $InstallDir $BinName

if (Test-Path $ExePath) {
    Remove-Item -Path $ExePath -Force
    Write-Host "Removed $ExePath"
} else {
    Write-Host "$ExePath was not found."
}

if ((Test-Path $InstallDir) -and ((Get-ChildItem -Path $InstallDir -Force | Measure-Object).Count -eq 0)) {
    Remove-Item -Path $InstallDir -Force
    Write-Host "Removed empty directory $InstallDir"
}

$UserPath = [Environment]::GetEnvironmentVariable("Path", "User")
if ($UserPath) {
    $Filtered = ($UserPath -split ";") | Where-Object { $_ -ne "" -and $_ -ne $InstallDir }
    [Environment]::SetEnvironmentVariable("Path", ($Filtered -join ";"), "User")
    Write-Host "Removed $InstallDir from User PATH."
}

$ConfigDir = Join-Path $env:APPDATA "rdbclient"
if ($Purge) {
    if (Test-Path $ConfigDir) {
        Remove-Item -Path $ConfigDir -Recurse -Force
        Write-Host "Removed configuration directory: $ConfigDir"
    }
} elseif (Test-Path $ConfigDir) {
    Write-Host "Preserved configuration directory: $ConfigDir (use -Purge to remove)"
}

Write-Host "Uninstall complete."
