# Gera o instalador NSIS por usuário (cargo-packager), o .sig e o latest.json no formato do updater do Tauri 2.
# Uso: pwsh crates/app/empacotamento/empacotar.ps1 -Versao 0.2.0 -Chave <caminho ou conteúdo da chave privada>
# A senha da chave, se houver, vem de ORQ_CHAVE_SENHA.
# Sem -Url, o instalador aponta para a release vX.Y.Z do GitHub. -Produto/-Binario diferentes só para teste.
param(
    [Parameter(Mandatory)][string]$Versao,
    [string]$Chave = $env:ORQ_CHAVE_ASSINATURA,
    [string]$Url,
    [string]$Notas = '-',
    [string]$Produto = 'Orquestrador',
    [string]$Identificador = 'dev.luansilvadb.orquestrador',
    # Nome do exe instalado; o 0.1.48 instalou `orquestrador.exe`.
    [string]$Binario = 'orquestrador',
    # Bin do crate orquestrador-app a empacotar.
    [string]$Origem = 'orquestrador',
    [string]$Saida,
    # Só monta o pacote com um exe já compilado.
    [switch]$SemBuild
)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$aqui = $PSScriptRoot
$raiz = (Resolve-Path (Join-Path $aqui '..\..\..')).Path
if (-not $Chave) { throw 'Falta a chave privada (-Chave ou ORQ_CHAVE_ASSINATURA).' }
$alvo = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $raiz 'target' }
if (-not $Saida) { $Saida = Join-Path $alvo 'pacote' }
$palco = Join-Path $Saida 'palco'
Remove-Item -Recurse -Force $Saida -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force $palco | Out-Null

# Roda o bloco sem a chave nem a senha dela no ambiente: os build scripts das dependências e o cargo-packager o herdariam.
function Invoke-SemChave([scriptblock]$Bloco) {
    $guardadas = $env:ORQ_CHAVE_ASSINATURA, $env:ORQ_CHAVE_SENHA
    $env:ORQ_CHAVE_ASSINATURA = $env:ORQ_CHAVE_SENHA = $null
    try { & $Bloco } finally { $env:ORQ_CHAVE_ASSINATURA, $env:ORQ_CHAVE_SENHA = $guardadas }
}

if (-not $SemBuild) {
    # Os caminhos deste PC não vão dentro do exe: Cargo, perfil e projeto viram prefixos neutros. Quando mais de um casa, o
    # rustc fica com o último, por isso vão do mais curto ao mais longo.
    $casaCargo = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
    $trocas = @(
        @{ De = $env:USERPROFILE; Para = '/perfil' }
        @{ De = $casaCargo; Para = '/cargo' }
        @{ De = $raiz; Para = '/projeto' }
    ) | Sort-Object { $_.De.Length }
    $remapear = $trocas | ForEach-Object { "--remap-path-prefix=$($_.De)=$($_.Para)" }

    # O remap não alcança o código C, e o `assert` do tree-sitter leva o `__FILE__`: o cl.exe corta o prefixo com
    # /d1trimfile, lido da variável _CL_. Nele vence o primeiro que casa, então vão do mais longo ao mais curto.
    $clAntes = $env:_CL_
    $cortar = $trocas[($trocas.Count - 1)..0] | ForEach-Object { "`"/d1trimfile:$($_.De.Replace('/', '\').TrimEnd('\'))`"" }
    $env:_CL_ = (@($env:_CL_) + $cortar) -join ' '

    $env:ORQ_VERSAO = $Versao
    $flagsAntes = $env:CARGO_ENCODED_RUSTFLAGS
    try {
        # O Cargo lê as flags de uma fonte só (variável, `[target.…]` com ou sem `cfg`, `build.rustflags`, arquivo
        # incluído). Em vez de repetir a escolha aqui, pergunta a ele: o build.rs de um pacote vazio, compilado desta mesma
        # pasta, recebe as que valem. Os remaps somam a elas em CARGO_ENCODED_RUSTFLAGS, que separa por 0x1F, então caminho
        # com espaço passa inteiro.
        $sonda = Join-Path $palco 'sonda'
        New-Item -ItemType Directory -Force (Join-Path $sonda 'src') | Out-Null
        Set-Content (Join-Path $sonda 'Cargo.toml') "[package]`nname = 'sonda'`nversion = '0.0.0'`nedition = '2021'`n[workspace]"
        Set-Content (Join-Path $sonda 'src\lib.rs') ''
        Set-Content (Join-Path $sonda 'build.rs') 'fn main() { std::fs::write("flags", std::env::var("CARGO_ENCODED_RUSTFLAGS").unwrap()).unwrap(); }'
        Invoke-SemChave { cargo build --quiet --manifest-path (Join-Path $sonda 'Cargo.toml') --target-dir (Join-Path $sonda 'target') }
        $atuais = "$(Get-Content -Raw (Join-Path $sonda 'flags'))" -split [char]0x1f
        $env:CARGO_ENCODED_RUSTFLAGS = (@($atuais | Where-Object { $_ }) + $remapear) -join [char]0x1f
        Invoke-SemChave { cargo build --release --locked -p orquestrador-app --bin $Origem }
    } finally {
        # Só o app é distribuído: o assinador, abaixo, compila com as flags de sempre.
        $env:ORQ_VERSAO = $null
        $env:CARGO_ENCODED_RUSTFLAGS = $flagsAntes
        $env:_CL_ = $clAntes
    }
}
$doPacote = Join-Path $palco "$Binario.exe"
Copy-Item (Join-Path $alvo "release\$Origem.exe") $doPacote

# O exe distribuído não leva o caminho do perfil de quem compilou: nem com `\` nem com `/`, em bytes simples ou em UTF-16
# (que pode começar em byte par ou ímpar), sem diferenciar maiúsculas.
$perfil = "$env:USERPROFILE".TrimEnd('\', '/')
if (-not $perfil) { throw 'USERPROFILE vazio: não há como conferir se o exe leva o caminho do perfil.' }
$bytes = [IO.File]::ReadAllBytes((Resolve-Path -LiteralPath $doPacote).ProviderPath)
$leituras = [Text.Encoding]::UTF8.GetString($bytes), [Text.Encoding]::Unicode.GetString($bytes), [Text.Encoding]::Unicode.GetString($bytes, 1, $bytes.Length - 1)
foreach ($procurado in $perfil.Replace('/', '\'), $perfil.Replace('\', '/')) {
    foreach ($leitura in $leituras) {
        $i = $leitura.IndexOf($procurado, [StringComparison]::OrdinalIgnoreCase)
        if ($i -lt 0) { continue }
        $trecho = $leitura.Substring($i, [Math]::Min(160, $leitura.Length - $i)) -replace '[\p{C}\uFFFD].*', ''
        throw "O $Binario.exe leva o caminho do perfil do usuário: $trecho. Veja pelo trecho qual parte o embutiu e troque o caminho na compilação."
    }
}

# O modelo inclui os hooks por caminho absoluto.
$hooks = Join-Path $aqui 'hooks.nsh'
$modelo = Join-Path $palco 'installer.nsi'
(Get-Content -Raw (Join-Path $aqui 'installer.nsi')).Replace('@@HOOKS@@', $hooks) | Set-Content -NoNewline -Encoding utf8 $modelo

$icone = Join-Path $aqui 'icon.ico'
$config = @{
    name = 'orquestrador'
    productName = $Produto
    version = $Versao
    identifier = $Identificador
    publisher = 'luansilvadb'
    formats = @('nsis')
    outDir = $Saida
    binariesDir = $palco
    binaries = @(@{ path = $Binario; main = $true })
    icons = @($icone)
    nsis = @{ installMode = 'currentUser'; template = $modelo; installerIcon = $icone }
} | ConvertTo-Json -Depth 5
$arquivoConfig = Join-Path $palco 'Packager.json'
Set-Content -Encoding utf8 $arquivoConfig $config

$packager = (Get-Command cargo-packager -ErrorAction SilentlyContinue).Source
if (-not $packager) { throw 'cargo-packager ausente: cargo install cargo-packager --version 0.11.8 --locked' }
$versaoPackager = "$(& $packager --version)"
if ($versaoPackager -notmatch '\b0\.11\.8\b') { throw "cargo-packager 0.11.8 exigido; encontrado: $versaoPackager" }
Push-Location $palco
try { Invoke-SemChave { & $packager --config $arquivoConfig -f nsis } } finally { Pop-Location }

$exe = Get-ChildItem $Saida -Filter '*-setup.exe' | Select-Object -First 1
if (-not $exe) { throw "cargo-packager não gerou o instalador em $Saida" }
# Mesmo nome do tauri-bundler, que o fluxo de release e as URLs já usam.
$nome = "${Produto}_${Versao}_x64-setup.exe"
if ($exe.Name -cne $nome) { $exe = Rename-Item $exe.FullName $nome -PassThru }
if (-not $Url) { $Url = "https://github.com/luansilvadb/orquestrador/releases/download/v$Versao/$nome" }

# Target próprio do workspace do assinador, fora do CARGO_TARGET_DIR: o `release publicar` e o e2e.ps1 o procuram aí.
$alvoAssinador = Join-Path $aqui 'assinador\target'
$assinador = Join-Path $alvoAssinador 'release\orquestrador-assinador.exe'
Invoke-SemChave { cargo build --release --locked --manifest-path (Join-Path $aqui 'assinador\Cargo.toml') --target-dir $alvoAssinador }
# O assinador recebe a chave na linha de comando: quando ela veio como conteúdo, vai por um arquivo temporário, para o
# conteúdo nunca aparecer lá.
$temporaria = $null
try {
    if (-not [IO.File]::Exists([IO.Path]::Combine($PWD.ProviderPath, $Chave))) {
        $temporaria = Join-Path ([IO.Path]::GetTempPath()) "orq-chave-$([guid]::NewGuid().ToString('N'))"
        Set-Content -NoNewline -LiteralPath $temporaria -Value $Chave
        $Chave = $temporaria
    }
    & $assinador assinar $Chave $exe.FullName $Versao
} finally {
    if ($temporaria) { Remove-Item -LiteralPath $temporaria -Force -ErrorAction SilentlyContinue }
}
& $assinador manifesto $Versao $Url "$($exe.FullName).sig" $Notas (Join-Path $Saida 'latest.json')
Write-Host "Pronto: $($exe.FullName), .sig e latest.json em $Saida"
