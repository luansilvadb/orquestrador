# Media Foundation do orquestrador-midia, opcional no Windows Server. Os formatos que exigem extensão da Microsoft Store
# (Ogg, Opus, VP8) pulam nos testes.
$ErrorActionPreference = 'Stop'
if ((Get-WindowsFeature Server-Media-Foundation).InstallState -ne 'Installed') {
    $r = Install-WindowsFeature Server-Media-Foundation
    if (-not $r.Success) { throw "Server-Media-Foundation não instalou: $($r.ExitCode)" }
}
