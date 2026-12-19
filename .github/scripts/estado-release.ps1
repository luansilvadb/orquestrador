# Estado da release de uma tag no repositório de GH_REPO: ausente, rascunho ou publicada. Outro erro do gh falha o passo.
# Release não encontrada sai com código diferente de zero: aqui ele não interrompe o script, é conferido.
param([Parameter(Mandatory)][string]$Tag)
$PSNativeCommandUseErrorActionPreference = $false
$view = gh release view $Tag --json isDraft 2>&1
if ($LASTEXITCODE -eq 0) {
    if (($view | ConvertFrom-Json).isDraft) { 'rascunho' } else { 'publicada' }
} elseif ("$view" -match 'not found') {
    'ausente'
} else {
    throw "gh release view falhou (código $LASTEXITCODE): $view"
}
