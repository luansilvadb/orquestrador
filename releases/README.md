# Releases

Cada versão publicada tem aqui seu arquivo de notas, `vX.Y.Z.md`, fonte única do corpo da release no GitHub e do `notes` do `latest.json`, sem edição manual.

## Política de versão

- A versão nova precisa ser maior que a última publicada: não há downgrade.
- Versão publicada não é refeita. Correção depois da publicação vira `X.Y.(Z+1)`.
- Mudança que quebra quem usa o app (dados, configuração ou atualização) precisa dizer isso em `Impacto da atualização`.

## Modelo do arquivo de notas

Copie para `releases/vX.Y.Z.md`. O título e as sete seções são obrigatórios, nesta ordem, com texto em cada uma:

```markdown
# Orquestrador vX.Y.Z

## Resumo
Uma ou duas frases sobre o que a versão entrega e por que vale a atualização.

## Novidades
O que o usuário passa a ter. Uma entrada por funcionalidade, com o comportamento real.

## Melhorias e correções
Ajustes e correções, com o efeito para quem usa.

## Impacto da atualização
O que muda para quem já tem a versão anterior: configuração, arquivos, comportamento padrão.

## Requisitos e limitações
Sistema, dependências externas e limites reais (inclusive o que ainda não faz).

## Instalação
Link da release, nome do instalador e como quem já tem o app recebe a atualização.

## Comparação com a versão anterior
Tabela: área, versão anterior, versão nova. Cite a versão anterior pelo nome (por exemplo, v0.1.6).
```

## Como escrever

- Em português, com acentos. Cada afirmação vem do código ou dos arquivos da versão (`git diff <anterior>..HEAD`); nada de funcionalidade que não existe.
- Links para a própria release usam a URL pública `https://github.com/luansilvadb/orquestrador/...`; caminhos relativos quebram na página da release.
- Descreva fallback com o limite real: por exemplo, "se a memória não puder ser lida, o teto fica em no máximo 2".

## Checklist de uma versão

A publicação sai deste PC, com um comando; não há GitHub Actions.

1. Suba a versão em `Cargo.toml` (`[workspace.package]`) e no `Cargo.lock` (`orquestrador-core` e `orquestrador-app`).
2. Escreva `releases/vX.Y.Z.md` a partir do modelo.
3. Faça o commit e o push na `main`.
4. Se quiser conferir antes, rode `cargo xtask release publicar X.Y.Z --ensaio`: confere, testa, gera o instalador e termina sem criar tag nem alterar nada no GitHub.
5. Rode `cargo xtask release publicar X.Y.Z`, que faz conferências, testes, clippy, instalador, tag, rascunho e publicação.

`--sem-testes` pula o `cargo test --workspace` e o `cargo clippy --workspace --all-targets -- -D warnings`; o resto continua. Nada mais roda os testes, então só o use se eles já passaram neste mesmo commit.

A versão publicada continua sendo decisão do mantenedor. O comando termina conferindo a última release pela API; para conferir à mão, use `gh api repos/luansilvadb/orquestrador/releases/latest --jq .tag_name`, não o `isLatest` de `gh release view`.

Pede `gh` logado, `cargo-packager` 0.11.8, `pwsh` e a [chave de assinatura](#chave-de-assinatura).

## Chave de assinatura

- Chave privada: `%USERPROFILE%\.tauri\orquestrador-updater.key`, fora do repositório, com acesso só para o usuário. É a que o `publicar` usa; `ORQ_CHAVE_ASSINATURA` (caminho ou conteúdo) indica outra.
- Senha: a chave nasceu sem. `cargo xtask release senha-da-chave` põe ou troca, num terminal; a chave pública continua a mesma, então os apps instalados não percebem. Com senha, o `publicar` (e o `--ensaio`) a pede no fim das conferências, antes dos testes; `ORQ_CHAVE_SENHA` serve no lugar do teclado. Sem senha, ele publica com um aviso.
- Guarde um backup, e a senha fora dele: uma chave cuja senha se perdeu vale o mesmo que nenhuma. Ao pôr ou trocar a senha, refaça o backup, porque a cópia antiga continua a abrir como antes. Sem a chave não há como publicar atualizações que os apps instalados aceitem; trocar a chave exige nova instalação manual em todos.
- O secret `TAURI_SIGNING_PRIVATE_KEY` no GitHub ficou da época do workflow: não é usado por nada e não substitui o backup, porque o GitHub não deixa lê-lo de volta.

## Correção editorial do corpo publicado

Corpo de release publicada errado ou fora do formato pode ser corrigido sem versão nova; só o corpo muda:

```powershell
cargo xtask release release-body X.Y.Z <pasta-temporária>\corpo.md
gh release edit vX.Y.Z --repo luansilvadb/orquestrador --notes-file <pasta-temporária>\corpo.md
cargo xtask release verify-body <pasta-temporária>\corpo.md releases/vX.Y.Z.md
```

Não mexa em tag, instalador, `.sig`, `latest.json`, versão nem nos flags de publicação. Se o conteúdo estiver errado, corrija antes a fonte. Depois confira pela API que nome, tag e assets continuam os mesmos.

## Se algo der errado

- **Antes da publicação** (conferências, testes, build ou conferência do rascunho): a release fica em rascunho ou nem é criada, e o app não a vê. Corrija a causa e rode `cargo xtask release publicar X.Y.Z` de novo. Se o código mudou, o mantenedor pode mover a tag enquanto não houver release publicada; o comando não move tag, então apague a antiga antes (`git tag -d vX.Y.Z` e `git push origin :refs/tags/vX.Y.Z`).
- **Durante a publicação** (`gh release edit --draft=false --latest`): a release pode já estar publicada mesmo com o comando falho. Não rode o comando de novo nem mova a tag; confira `releases/latest` na API e o `latest.json` público. Se apontam para a tag, ela está publicada e a correção vira versão nova.
- **Chave de assinatura ausente**: o comando para nas conferências. O backup está em [Chave de assinatura](#chave-de-assinatura). Não escreva a chave em arquivo versionado.
