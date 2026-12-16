# Ponta a ponta local, sem tocar na instalação real: chave temporária, produto `OrquestradorTeste`, exe `orquestrador-teste`.
# 1. O updater do 0.1.48 (compat-tauri, tauri-plugin-updater 2.14.1) instala a 0.2.0-teste.1 pelo instalador novo.
# 2. A .1 abre sozinha (/R), acha a .2 no latest.json local, baixa, valida, instala e reabre.
# 3. Confere registro e exe, desinstala e confere a limpeza. Exige o cargo-packager e Python (servidor HTTP).
# Antes do passo 1, grava as associações por extensão de uma instalação antiga, que o instalador novo tem de tirar.
param(
    [string]$Raiz = (Join-Path $env:TEMP 'orq-e2e'),
    [int]$Porta = 8765,
    [switch]$SemBuild
)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$aqui = $PSScriptRoot
$produto = 'OrquestradorTeste'
$binario = 'orquestrador-teste'
$chaveReg = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\$produto"
$base = "http://127.0.0.1:$Porta"
$versoes = '0.2.0-teste.1', '0.2.0-teste.2'
$classes = 'HKCU:\Software\Classes'
$progId = "$produto.File"
# Valor de "outro app" na mesma chave: nem a instalação nem a desinstalação podem tocar nele.
$alheio = "$produto.Alheio"
$openWith = "$classes\.txt\OpenWithProgids"
$menus = "$classes\*\shell\$produto", "$classes\Directory\shell\$produto", "$classes\Directory\Background\shell\$produto"
# As 52 extensões que as versões antigas registravam; lista própria, para não conferir o hooks.nsh com ele mesmo.
$extensoes = -split 'txt md json jsonc yaml yml toml ini cfg conf env xml csv log js jsx mjs cjs ts tsx css scss less html htm vue py rs go java kt c h cpp hpp cs rb php sh ps1 bat cmd sql gitignore editorconfig properties lock dockerfile makefile swift dart scala'
if (Test-Path $chaveReg) { throw "$produto já instalado; desinstale antes." }

New-Item -ItemType Directory -Force $Raiz, "$Raiz\srv", "$Raiz\local" | Out-Null
cargo build --release --locked --manifest-path (Join-Path $aqui 'assinador\Cargo.toml') --target-dir (Join-Path $aqui 'assinador\target')
cargo build --release --locked --manifest-path (Join-Path $aqui 'compat-tauri\Cargo.toml') --target-dir (Join-Path $aqui 'compat-tauri\target')
$assinador = Join-Path $aqui 'assinador\target\release\orquestrador-assinador.exe'
$compat = Join-Path $aqui 'compat-tauri\target\release\orquestrador-compat-tauri.exe'
$chave = Join-Path $Raiz 'teste.key'
if (-not (Test-Path $chave)) { & $assinador chaves $chave | Out-Null }
$pub = (Get-Content -Raw (Join-Path $Raiz 'teste.pub')).Trim()

if (-not $SemBuild) {
    $env:ORQ_ATUALIZACAO_URL = "$base/latest.json"
    $env:ORQ_ATUALIZACAO_CHAVE = $pub
    # Mutex e pipe próprios: com o app real aberto, o de teste não cede a vez a ele.
    $env:ORQ_INSTANCIA = 'orquestrador-teste'
    foreach ($v in $versoes) {
        $nome = "${produto}_${v}_x64-setup.exe"
        & pwsh (Join-Path $aqui 'empacotar.ps1') -Versao $v -Chave $chave -Produto $produto -Binario $binario `
            -Url "$base/$v/$nome" -Saida (Join-Path $Raiz $v)
    }
    Remove-Item env:ORQ_ATUALIZACAO_URL, env:ORQ_ATUALIZACAO_CHAVE, env:ORQ_INSTANCIA
}
foreach ($v in $versoes) {
    New-Item -ItemType Directory -Force "$Raiz\srv\$v" | Out-Null
    Copy-Item "$Raiz\$v\*-setup.exe" "$Raiz\srv\$v\"
    & $assinador verificar $pub $v "$Raiz\$v\latest.json" (Get-Item "$Raiz\$v\*-setup.exe").FullName
    & $compat verificar $pub "$Raiz\$v\latest.json" (Get-Item "$Raiz\$v\*-setup.exe").FullName
}
# O 0.1.48 consulta tauri.json (a .1); o app novo consulta latest.json (a .2).
Copy-Item "$Raiz\$($versoes[0])\latest.json" "$Raiz\srv\tauri.json"
Copy-Item "$Raiz\$($versoes[1])\latest.json" "$Raiz\srv\latest.json"

$servidor = Start-Process python -ArgumentList '-m', 'http.server', $Porta, '--bind', '127.0.0.1', '--directory', "$Raiz\srv" -PassThru -WindowStyle Hidden
$antigoLocal = $env:LOCALAPPDATA
function versao { (Get-ItemProperty $chaveReg -ErrorAction SilentlyContinue).DisplayVersion }
function esperar([string]$v, [int]$s) {
    $fim = (Get-Date).AddSeconds($s)
    while ((Get-Date) -lt $fim) { if ((versao) -eq $v) { return } ; Start-Sleep -Milliseconds 500 }
    throw "Tempo esgotado esperando $v (registro: $(versao))"
}
# Os valores de .txt\OpenWithProgids como `nome|tipo|dados`, em ordem.
function valoresTxt {
    $k = Get-Item -LiteralPath $openWith -ErrorAction SilentlyContinue
    if ($k) { $k.GetValueNames() | ForEach-Object { '{0}|{1}|{2}' -f $_, $k.GetValueKind($_), ($k.GetValue($_) -join ' ') } | Sort-Object }
}
# Fora o que o teste grava com o nome do produto, o que já havia na chave é do usuário.
$previos = @(valoresTxt | Where-Object { $_ -notlike "$produto.*" })
# Depois de instalar ou desinstalar, sobram os valores do usuário e o alheio, iguais, e nada mais.
$esperados = @($previos) + "$alheio|String|" | Sort-Object
try {
    Start-Sleep 1
    # Dados do app (config, interface, migração) numa pasta isolada; o NSIS usa a pasta real só para o padrão, trocado por /D.
    $env:LOCALAPPDATA = "$Raiz\local"
    $destino = "$Raiz\instalado"
    # Instalação antiga: associação em .txt, ProgID próprio e SupportedTypes. O New-Item -Force recria a chave, então
    # a do usuário só é criada se faltar.
    if (-not (Test-Path -LiteralPath $openWith)) { New-Item -Path $openWith -Force | Out-Null }
    foreach ($nome in $progId, $alheio) { New-ItemProperty -LiteralPath $openWith -Name $nome -PropertyType String -Value '' -Force | Out-Null }
    New-Item -Path "$classes\$progId\shell\open\command" -Force -Value "`"$destino\$binario.exe`" `"%1`"" | Out-Null
    New-Item -Path "$classes\Applications\$binario.exe\SupportedTypes" -Force | Out-Null
    New-ItemProperty -LiteralPath "$classes\Applications\$binario.exe\SupportedTypes" -Name '.txt' -PropertyType String -Value '' | Out-Null
    if (@(valoresTxt) -notcontains "$progId|String|") { throw 'A instalação antiga não foi simulada' }
    Write-Host "instalação antiga simulada (do usuário em .txt: $($previos -join '; ')): ok"
    & $compat instalar $pub "$base/tauri.json" "/D=$destino"
    esperar $versoes[0] 120
    Write-Host "0.1.48 (Tauri) → $($versoes[0]): ok"
    esperar $versoes[1] 300
    Write-Host "$($versoes[0]) → $($versoes[1]) pelo app: ok"
    # A .2 reabre (/R); espera o processo e encerra antes de ele ir longe na etapa dos CLIs.
    $fim = (Get-Date).AddSeconds(60)
    while (-not (Get-Process $binario -ErrorAction SilentlyContinue) -and (Get-Date) -lt $fim) { Start-Sleep -Milliseconds 300 }
    $reaberto = [bool](Get-Process $binario -ErrorAction SilentlyContinue)
    Get-Process $binario -ErrorAction SilentlyContinue | Stop-Process -Force
    if (-not $reaberto) { throw "A $($versoes[1]) não reabriu" }
    Write-Host 'reabriu sozinho: ok'
    $instalado = (Get-FileHash "$destino\$binario.exe").Hash
    $esperado = (Get-FileHash "$Raiz\$($versoes[1])\palco\$binario.exe").Hash
    if ($instalado -ne $esperado) { throw 'O exe instalado não é o da .2' }
    $r = Get-ItemProperty $chaveReg
    if ($r.Publisher -ne 'luansilvadb' -or $r.UninstallString -ne "`"$destino\uninstall.exe`"") { throw "Registro inesperado: $($r | Out-String)" }
    if (-not (Test-Path -LiteralPath "HKCU:\Software\Classes\*\shell\$produto\command")) { throw 'Hook de pós-instalação não rodou' }
    Write-Host 'exe, registro e hooks: ok'
    $atuais = @(valoresTxt)
    if (-not (Test-Path -LiteralPath $openWith) -or ($atuais -join "`n") -ne ($esperados -join "`n")) {
        throw "A instalação deveria deixar em .txt\OpenWithProgids só [$($esperados -join '; ')]; há [$($atuais -join '; ')]"
    }
    foreach ($k in "$classes\$progId", "$classes\Applications\$binario.exe\SupportedTypes") {
        if (Test-Path -LiteralPath $k) { throw "A instalação deixou $k" }
    }
    $presas = @($extensoes | Where-Object { (Get-Item -LiteralPath "$classes\.$_\OpenWithProgids" -ErrorAction SilentlyContinue)?.GetValueNames() -contains $progId })
    if ($presas) { throw "A instalação deixou $progId em: $($presas -join ', ')" }
    Write-Host "associações antigas removidas ($($extensoes.Count) extensões conferidas), alheio e do usuário intactos: ok"
} finally {
    try {
        $env:LOCALAPPDATA = $antigoLocal
        Get-Process $binario -ErrorAction SilentlyContinue | Stop-Process -Force
        if (Test-Path "$Raiz\instalado\uninstall.exe") {
            Start-Process "$Raiz\instalado\uninstall.exe" -ArgumentList '/S' -Wait
            $fim = (Get-Date).AddSeconds(30)
            while ((Test-Path $chaveReg) -and (Get-Date) -lt $fim) { Start-Sleep -Milliseconds 300 }
        }
        Stop-Process -Id $servidor.Id -Force -ErrorAction SilentlyContinue
        # O que a desinstalação deixou, anotado antes de a limpeza abaixo apagar.
        $sobras = @(@($menus) + "$classes\$progId" + "$classes\Applications\$binario.exe" | Where-Object { Test-Path -LiteralPath $_ })
        $txtDepois = @(valoresTxt)
    } finally {
        # Sempre: tira o que o teste gravou, sem apagar a chave .txt nem os valores do usuário.
        foreach ($nome in $progId, $alheio) { Remove-ItemProperty -LiteralPath $openWith -Name $nome -ErrorAction SilentlyContinue }
        foreach ($k in @($menus) + "$classes\$progId" + "$classes\Applications\$binario.exe" + "HKCU:\Software\luansilvadb\$produto") {
            if (Test-Path -LiteralPath $k) { Remove-Item -LiteralPath $k -Recurse -Force }
        }
    }
}
if (Test-Path $chaveReg) { throw 'A desinstalação deixou a chave de registro' }
if ($sobras) { throw "A desinstalação deixou: $($sobras -join '; ')" }
if (($txtDepois -join "`n") -ne ($esperados -join "`n")) {
    throw "A desinstalação mudou .txt\OpenWithProgids: esperado [$($esperados -join '; ')]; há [$($txtDepois -join '; ')]"
}
Write-Host 'desinstalação limpa: ok'
