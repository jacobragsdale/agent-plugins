# Existing standard review account. No setup, sync, seeding, or device changes.
$Origin = 'https://marketplace.contoso.test:9443'
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$bin = Join-Path $env:LOCALAPPDATA 'agent-plugins\bin'
$cli = Join-Path $bin 'agent-plugins.exe'
function Read-PluginData {
    $raw = & $cli @args --json
    if ($LASTEXITCODE -ne 0) { throw 'Inventory request failed' }
    $result = $raw | Out-String | ConvertFrom-Json
    if (!$result.ok) { throw 'Invalid CLI result' }
    $result.data
}
function Read-Selection {
    @(Read-PluginData agents | Where-Object selected | ForEach-Object targetId | Sort-Object) -join ','
}
$web = [Net.WebClient]::new()
$web.UseDefaultCredentials = $true
try {
    $health = $web.DownloadString("$Origin/api/health") | ConvertFrom-Json
    $manifest = $web.DownloadString("$Origin/downloads/manifest.json") | ConvertFrom-Json
    $item = $manifest.release.platforms | Where-Object id -eq windows
    $hash = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData(
        $web.DownloadData("$Origin/downloads/$($item.file)")))
    if ($hash -ne $item.sha256 -or $hash -ne (Get-FileHash $cli).Hash) { throw 'Helper mismatch' }
} finally { $web.Dispose() }
foreach ($path in @($cli,(Join-Path $bin 'agent-plugins-link.exe'))) {
    if ((Get-AuthenticodeSignature $path).Status -ne 'Valid') { throw 'Signature mismatch' }
}
$clientVersion = & $cli --version
if ($health.serverVersion -ne $manifest.release.version -or $clientVersion -ne "agent-plugins $($manifest.release.version)" -or
    $health.latestClientVersion -ne $manifest.release.version) { throw 'Release mismatch' }
$before = Read-Selection
$oc = Read-PluginData agents | Where-Object targetId -eq opencode
$version = opencode --version
if (!$oc.detected -or $oc.detectedVersion -ne $version) { throw 'OpenCode detection mismatch' }
$doctor = Read-PluginData doctor
$checks = @{}
foreach ($row in $doctor.checks) { $checks[$row.id] = $row.status }
foreach ($id in @('marketplace.health','marketplace.auth','path.cli','scheduled-sync','ai-apps')) {
    if ($checks[$id] -ne 'pass') { throw "Unhealthy check $id" }
}
if ((Read-PluginData whoami).marketplaceUrl -ne $Origin) { throw 'Unexpected marketplace' }
$sql = 'official/sql-migration-review'
$search = Read-PluginData search 'reviewing sql migraton' --kind skill
$bundle = Read-PluginData search onboarding --kind bundle
if ($search.stale -or $bundle.stale -or $search.packages[0].id -ne $sql -or
    !$search.packages[0].teamVerified -or $search.packages[0].marketplaceUrl -ne "$Origin/p/$sql" -or
    $bundle.bundles[0].marketplaceUrl -ne "$Origin/bundles/official/onboarding" -or
    (Read-PluginData show $sql).id -ne $sql -or (Read-PluginData show official/onboarding).id -ne 'official/onboarding') {
    throw 'Search fixture drift'
}
$installed = @((Read-PluginData list) | Where-Object id -eq $sql).Count -gt 0
$guides = @{}
foreach ($guide in @('agent-plugins','publish')) {
    $guides[$guide] = (Get-FileHash (Join-Path $HOME ".agents\skills\$guide\SKILL.md")).Hash
}
if ($before -ne (Read-Selection)) { throw 'Selected apps changed' }
[ordered]@{
    server=$health.serverVersion; helper=$clientVersion; sha256=$hash; signatures='valid'
    client=$version; detected=$oc.detected; selected=$oc.selected; enabled=$oc.enabled
    selection=$before; installed=$installed; guides=$guides; checks=$checks
} | ConvertTo-Json -Compress -EscapeHandling EscapeNonAscii
