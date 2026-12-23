# Publica a versão seguinte à da última tag: confere, testa, compila, empacota com o Velopack, faz o push da main e
# sobe a release no GitHub.
# Uso: ./publicar.ps1 [patch|minor|major] (PowerShell 7; o padrão é `patch`). Pede .NET SDK 8 ou mais novo e `gh`
# logado; o `vpk`, o próprio script baixa para `target/`, na versão do crate `velopack`.
param([ValidateSet('patch', 'minor', 'major')][string]$Parte = 'patch')
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
Set-Location $PSScriptRoot

if ((git branch --show-current) -ne 'main' -or (git status --porcelain)) { throw 'Publique da main, sem mudanças pendentes.' }

git fetch --tags
# A de maior versão: com duas tags no mesmo commit, o `git describe` pode devolver a errada.
$ultima = git for-each-ref --count=1 --sort=-v:refname --format='%(refname:short)' 'refs/tags/v*'
$x, $y, $z = [int[]]$ultima.TrimStart('v').Split('.')
$versao = @{ patch = "$x.$y.$($z + 1)"; minor = "$x.$($y + 1).0"; major = "$($x + 1).0.0" }[$Parte]
Write-Host "Última versão: $ultima. Nova: v$versao."

# O `vpk` é o do projeto, na versão do crate `velopack`: o global fica como está.
$velopack = (Select-String '^velopack = "=(.+)"' crates/app/Cargo.toml).Matches.Groups[1].Value
$vpk = "target/vpk-$velopack/vpk.exe"
if (-not (Test-Path $vpk)) { dotnet tool install vpk --version $velopack --tool-path (Split-Path $vpk) }

cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings

# A pasta do perfil não vai no exe: `--remap-path-prefix` no Rust e `/d1trimfile` no C (o cl.exe lê `_CL_`).
cargo build --release --locked -p orquestrador-app `
    --config "build.rustflags=['--remap-path-prefix=$env:USERPROFILE=/perfil']" `
    --config "env._CL_='`"/d1trimfile:$env:USERPROFILE`"'"

# Notas: os títulos dos commits desde a última tag. O `--output` grava o UTF-8 do git sem passar pelo console.
$saida = 'target/publicar'
Remove-Item -Recurse -Force $saida -ErrorAction Ignore
$null = New-Item -ItemType Directory "$saida/app"
git log "$ultima..HEAD" --no-merges --format='- %s' --output="$saida/notas.md"

Copy-Item target/release/orquestrador.exe "$saida/app"
& $vpk pack -u OrquestradorApp -v $versao -p "$saida/app" -e orquestrador.exe -o "$saida/pacote" --packTitle Orquestrador `
    --packAuthors luansilvadb -i crates/app/empacotamento/icon.ico --releaseNotes "$saida/notas.md" --noPortable

git push origin main
& $vpk upload github -o "$saida/pacote" --repoUrl https://github.com/luansilvadb/orquestrador --token (gh auth token) --publish `
    --tag "v$versao" --releaseName "Orquestrador v$versao" --targetCommitish (git rev-parse HEAD)
