# orquestrador-git

Tela Git da lateral e as vistas de comparação e de conflito do editor.

## Montagem

```rust
orquestrador_git::init(cx); // uma vez, depois de gpui_kit::init: F8/Shift+F8 e Ctrl+S, e aquece o realce do editor
let fonte: Fonte = Arc::new(FonteCore(projetos.core(&id)?)); // os comandos pelo Core do projeto
let guarda = GuardaGit::new();                               // uma por projeto, compartilhada entre as telas
let tela = cx.new(|cx| TelaGit::new(fonte.clone(), guarda.clone(), window, cx));
```

`FonteGit` é o trait com os comandos (`estado`, `stage`, `commit`, `review_diff`, `conflict`...); `simulado::Simulado`
é a implementação com dados fixos, para testes.

## `TelaGit` (lateral)

- Métodos: `definir_ativa(bool)` (tela Git aberta: grafo e histórico só consultam assim), `definir_travado(bool)`
  (executores vivos), `definir_selecionado(Option<Alvo>)` (aba aberta no editor, marca a linha), `pedir_historico(Option<String>)`
  (abre o Histórico do projeto ou do arquivo), `cutucar()` (evento de executor: relê o status já), `atualizar()`, `estado()`.
- Eventos `EventoGit`: `AbrirAlvo { alvo, permanente }` (clique abre em prévia, duplo clique de vez),
  `AbrirArquivo { caminho, permanente }`, `Estado(Option<Estado>)` (badge e barra de status; só quando muda).

## `VisaoDiff` (aba do editor)

`VisaoDiff::new(fonte, guarda, alvo, window, cx)` com `Alvo::Diff { lado, caminho }` (relido a cada 2,5 s enquanto ativa)
ou `Alvo::Commit { hash, caminho }` (lido uma vez). Métodos: `definir_ativa`, `definir_travado`, `definir_rascunho`
(edição não salva do arquivo no editor, na aba dele ou na de conflito, bloqueia descartar), `pode_descartar`,
`alternar_modo`, `modo() -> diff::Modo` (`LadoALado`/`Unificado`; antes `DiffMode` do Kit),
`passo`, `escolher`, `proporcao`/`definir_proporcao` (divisor, 15 a 85), `rolagem`, `faixa_atual`, `selecao`. Eventos `EventoDiff`: `AtualizarGit`,
`AbrirLinha { caminho, linha }`.

O corpo é o comparador próprio (módulo interno `comparador`), porte do `FileDiff` do `@pierre/diffs` 1.2.12 com esta
configuração: a fonte de código do tema (`tema::FONTE_CODIGO`, Consolas 15,5/19 px, a largura que o Chromium desenha), calha com número e −/+, vão de 40 px com divisor arrastável e ações do bloco,
células vazias hachuradas, `word-alt`, régua e F8/Shift+F8 pela geometria calculada.
Ctrl+C copia a seleção; setas, PageUp/PageDown, Home/End rolam. A régua (10 px na borda direita, marcas clicáveis) e a
barra de 14 px (`orquestrador_ui::barra`) têm faixas separadas: a barra fica por cima do comparador, logo à esquerda da
régua.

## `VisaoConflito` (aba do editor)

`VisaoConflito::new(fonte, guarda, caminho, rascunho, window, cx)`; `rascunho` vem da recuperação. Métodos: `mostrar`
(a aba voltou a ser a atual), `definir_travado`, `definir_arquivo_sujo` (edição não salva na aba de arquivo bloqueia
gravar a resolução), `rascunho()`. Eventos `EventoConflito`:
`Rascunho(RascunhoConflito)` (sujo e recuperação), `AtualizarGit`, `Fechar` (resolvido ou removido). O texto final usa o
`Documento`, o `Minimapa` e a `BarraDoEditor` (por cima do minimapa) do `orquestrador-editor`.

Na tela Git, Shift+F10 e a tecla de menu abrem o menu de contexto da linha focada.
