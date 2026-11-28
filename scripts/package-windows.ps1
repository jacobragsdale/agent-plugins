<#
.SYNOPSIS
Builds the Windows installers for the Agent Plugins desktop app.

.DESCRIPTION
Builds the release executables, then:

  src-tauri\target\release\bundle\nsis\Agent Plugins_<version>_x64-setup.exe   (per user, NSIS)
  src-tauri\target\release\bundle\msi\Agent Plugins_<version>_x64_en-US.msi    (every user, WiX 3)

Needs the Rust toolchain with the MSVC build tools and a Windows SDK (gpui
compiles its shaders with the SDK's fxc.exe), NSIS (makensis.exe), and the WiX
Toolset 3 (candle.exe and light.exe). Each tool is found on PATH, in its usual
install folder, or in the folder named by -NsisDir / -WixDir (or the WIX
environment variable the WiX installer sets).

.EXAMPLE
pwsh scripts/package-windows.ps1
pwsh scripts/package-windows.ps1 -SkipBuild -Only nsis
#>
[CmdletBinding()]
param(
    # Use the executables already in target\release instead of building them.
    [switch]$SkipBuild,
    [ValidateSet('all', 'nsis', 'msi')]
    [string]$Only = 'all',
    [string]$NsisDir,
    [string]$WixDir
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$crate = Join-Path $root 'src-tauri'
$release = Join-Path $crate 'target\release'

function Find-Tool([string]$Name, [string[]]$Folders) {
    $onPath = Get-Command $Name -ErrorAction SilentlyContinue
    if ($onPath) { return $onPath.Source }
    foreach ($folder in $Folders) {
        if ($folder -and (Test-Path -LiteralPath (Join-Path $folder $Name))) {
            return Join-Path $folder $Name
        }
    }
    throw "Could not find $Name. Looked on PATH and in: $($Folders -join ', ')"
}

function Invoke-Tool([string]$Tool, [string[]]$Arguments) {
    & $Tool @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$(Split-Path -Leaf $Tool) failed with exit code $LASTEXITCODE." }
}

$manifest = Get-Content -LiteralPath (Join-Path $crate 'Cargo.toml') -Raw
if ($manifest -notmatch '(?m)^version\s*=\s*"([^"]+)"') { throw 'Could not read the version from src-tauri\Cargo.toml.' }
$version = $Matches[1]

if (-not $SkipBuild) {
    # The app and its console twin; the validators stay behind the `tools` feature.
    Invoke-Tool 'cargo' @('build', '--release', '--manifest-path', (Join-Path $crate 'Cargo.toml'), '--bin', 'agent-plugins', '--bin', 'agent-plugins-console')
}
foreach ($binary in 'agent-plugins.exe', 'agent-plugins-console.exe') {
    if (-not (Test-Path -LiteralPath (Join-Path $release $binary))) { throw "$binary is not in $release. Build first, or drop -SkipBuild." }
}

if ($Only -in 'all', 'nsis') {
    $makensis = Find-Tool 'makensis.exe' @($NsisDir, "${env:ProgramFiles(x86)}\NSIS", "$env:ProgramFiles\NSIS")
    $out = Join-Path $release 'bundle\nsis'
    New-Item -ItemType Directory -Force -Path $out | Out-Null
    $installer = Join-Path $out "Agent Plugins_${version}_x64-setup.exe"
    Invoke-Tool $makensis @('/V2', "/DVERSION=$version", "/DSOURCE=$release", "/DOUTFILE=$installer", (Join-Path $crate 'windows\installer.nsi'))
    Write-Host "Built $installer"
}

if ($Only -in 'all', 'msi') {
    $wixFolders = @($WixDir, $(if ($env:WIX) { Join-Path $env:WIX 'bin' }), "${env:ProgramFiles(x86)}\WiX Toolset v3.14\bin", "${env:ProgramFiles(x86)}\WiX Toolset v3.11\bin")
    $candle = Find-Tool 'candle.exe' $wixFolders
    $light = Find-Tool 'light.exe' $wixFolders
    $out = Join-Path $release 'bundle\msi'
    $work = Join-Path $release 'bundle\wix'
    New-Item -ItemType Directory -Force -Path $out, $work | Out-Null
    $object = Join-Path $work 'installer.wixobj'
    $installer = Join-Path $out "Agent Plugins_${version}_x64_en-US.msi"
    Invoke-Tool $candle @('-nologo', '-arch', 'x64', "-dVersion=$version", "-dSourceDir=$release", "-dIcon=$(Join-Path $crate 'icons\icon.ico')", '-out', $object, (Join-Path $crate 'windows\installer.wxs'))
    # -sval skips the validation suite, which needs the Windows Installer
    # service and so fails in a session without a desktop (ssh, some CI agents).
    Invoke-Tool $light @('-nologo', '-sval', '-spdb', '-cultures:en-us', '-out', $installer, $object)
    Write-Host "Built $installer"
}
