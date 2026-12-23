# Publica a versão X.Y.Z: confere, testa, compila, empacota com o Velopack, faz o push da main e sobe a release no GitHub.
# Uso: ./publicar.ps1 0.7.0 (PowerShell 7). Pede `gh` logado e `vpk` 1.2.161, a mesma versão do crate `velopack`
# (`dotnet tool install -g vpk --version 1.2.161`).
param([Parameter(Mandatory)][ValidatePattern('^\d+\.\d+\.\d+$')][string]$Versao)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
Set-Location $PSScriptRoot

if ((git branch --show-current) -ne 'main' -or (git status --porcelain)) { throw 'Publique da main, sem mudanças pendentes.' }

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
git fetch --tags
$ultima = git describe --tags --abbrev=0
git log "$ultima..HEAD" --no-merges --format='- %s' --output="$saida/notas.md"

Copy-Item target/release/orquestrador.exe "$saida/app"
vpk pack -u OrquestradorApp -v $Versao -p "$saida/app" -e orquestrador.exe -o "$saida/pacote" --packTitle Orquestrador `
    --packAuthors luansilvadb -i crates/app/empacotamento/icon.ico --releaseNotes "$saida/notas.md" --noPortable

git push origin main
vpk upload github -o "$saida/pacote" --repoUrl https://github.com/luansilvadb/orquestrador --token (gh auth token) --publish `
    --tag "v$Versao" --releaseName "Orquestrador v$Versao" --targetCommitish (git rev-parse HEAD)
