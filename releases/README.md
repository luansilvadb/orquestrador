# Releases

Cada versão tem aqui as notas dela, `vX.Y.Z.md`: é o texto que vai para a release no GitHub. O formato é livre, e umas poucas linhas do que mudou bastam. Se a primeira linha for um título (`# …`), ele não vai.

## Publicar uma versão

A publicação sai deste PC, com um comando.

1. Suba a versão em `Cargo.toml` (`[workspace.package]`) e nos pacotes do projeto no `Cargo.lock`.
2. Escreva `releases/vX.Y.Z.md`.
3. Faça o commit e o push na `main`.
4. Rode `cargo xtask release publicar X.Y.Z`: confere, testa, gera o instalador, sobe e publica.

Com `--ensaio`, ele vai até o instalador e não mexe no GitHub. Com `--sem-testes`, pula os testes e o clippy.

Pede `gh` logado, `cargo-packager` 0.11.8 e `pwsh`.

## O que vale saber

- A versão nova é sempre maior que a última. Versão publicada não se refaz: a correção vira `X.Y.(Z+1)`.
- As atualizações não são assinadas: o app instala o que está na última release deste repositório. Só a 0.6.0 e as mais novas aceitam isso; da 0.5.2 para trás, é preciso baixar o instalador e rodá-lo à mão.
- Se o comando falhar **antes** de publicar, a release fica em rascunho e o app não a vê: corrija e rode de novo. Se o código mudou e a tag já existia, apague-a antes (`git tag -d vX.Y.Z` e `git push origin :refs/tags/vX.Y.Z`).
- Se falhar **durante** a publicação, ela pode já ter saído. Confira antes de rodar de novo: `gh api repos/luansilvadb/orquestrador/releases/latest --jq .tag_name`.
- Para corrigir só o texto de uma release: `cargo xtask release release-body X.Y.Z corpo.md` e `gh release edit vX.Y.Z --notes-file corpo.md`.
