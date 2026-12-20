# vendor

Cópias de crates de terceiros com alterações mínimas, ligadas por `[patch.crates-io]` no `Cargo.toml` da raiz.

## gpui-base 0.9.1

Origem: o pacote `gpui-base` 0.9.1 do crates.io (repositório `longbridge/gpui-kit`, `crates/base`, commit
`39ab849a93b5f15507b969164d49891db8d5b470`), parte do GPUI Kit 0.9.1. Licença Apache-2.0 (`gpui-base/LICENSE-APACHE`).
Cada trecho alterado leva o comentário `Orquestrador:`.

Alterações:

- Blocos entre linhas (o widget do bloco do Git do editor): `DisplayMap::set_blocks`, com a altura reservada acima de
  uma linha do buffer (ou abaixo da última). `display_row_top`, `display_row_at_y` e `buffer_line_box_top` trocam a
  conta `linha × altura` nos pontos que convertem linha e posição vertical (faixa visível, altura rolável, cursor,
  rolar até o cursor, clique, régua, marcas da calha, dobras, guias de recuo, números de linha, fundo da linha atual,
  seleção). `LineLayout` ganha `block_top`/`block_bottom`, somados no tamanho e no desenho. No estado: `set_blocks`,
  `block_bounds(linha)` (onde desenhar o widget) e `gutter_width()`.
- Quebra de linha como a do Chromium com o `white-space: break-spaces` do CodeMirror (`browser_linebreaks`): UAX #14
  mais a tabela ASCII do Blink (quebra antes de `(` `<` `[` `{`, depois de `-` e `?`); cada espaço é ponto de quebra e
  conta na largura. O recuo de continuação conta espaços e tabs, como `wrap-indent.ts`. `wrap_line_boundaries` expõe a
  conta para testes.
- `RangeDecorationStyle::Lines`: fundo na largura toda das linhas que o trecho toca (o fundo das linhas novas do bloco
  aberto).
- Cor do texto selecionado nos campos: `InputEditorStyle::selection_foreground` (`None` mantém a cor); o `TextElement`
  parte os runs nos limites da seleção (`recolor_selected_runs`) com o campo focado e a janela ativa.
- `RangeDecorationStyle::InlineBox` e `RangeDecoration::with_ring`: a caixa da marca inline do CodeMirror (fundo e anel
  interno de 1 px, 1 px mais baixa em cima e embaixo), usada no par de colchetes sob o cursor.
- Seleção sem foco: `InputEditorStyle::inactive_selection` (`None` mantém o original, que esconde a seleção sem foco);
  com a cor, a seleção sem foco ou com a janela inativa continua à vista nela (`selection_color`).
- Cursor da coluna 0: `caret_beside_gutter` leva o cursor arredondado para baixo da medianiz ao primeiro pixel depois
  dela.
- Código inline do texto (`text/inline.rs`, `text/inline_flow.rs`): a margem horizontal do estilo (`margin-inline`) soma
  aos recuos do trecho e o fundo a desconta (`code_margins`).
- Colar (`insert_clipboard`): CRLF e CR solto do clipboard viram LF antes de entrar no buffer, que só usa LF; o fim de
  linha do arquivo é aplicado ao gravar. Sem isso, texto copiado no Windows era gravado com CRCRLF e a aba ficava suja
  para sempre. Coberto por `colar_crlf_grava_com_o_fim_de_linha_do_arquivo` em `crates/editor/tests/ui.rs`.
- Barra de rolagem como a do VS Code (`scrollbar.rs`): `ScrollbarMode::HoverArea` aparece com o mouse em qualquer ponto
  da área que a barra cobre (não só na faixa) ou com rolagem; ao sair da área apaga na hora e, sem o mouse nela, depois
  do `idle` sem rolagem; não some com o polegador arrastado, e só esmaece, sem deslizar para a borda. A saída da janela
  conta como saída da área. `Scrolling`, `Hover` e `Always` continuam como eram.
- Fade linear em `HoverArea` (`scrollbar.rs`, `VisibilityAnimation::linear`): a barra aparece e apaga em linha reta, como
  no VS Code. A curva do Kit para apagar (`ease_in_cubic`) acelera no fim, e o começo quase não se vê; os outros modos
  continuam com ela. Coberto por `barra_do_editor_fica_por_cima_do_minimapa` em `crates/editor/tests/ui.rs`.
- `ScrollbarHandle::scroll_activity` (padrão `None`: qualquer mudança de offset revela): quem muda o offset sozinho
  devolve um contador e só a mudança dele revela; o arrasto e o clique no trilho a própria barra já conta.
- A barra lê o relógio do GPUI (`background_executor().now()`, e o `Instant` passa a ser o do `web_time`), para a
  espera e o fade poderem ser testados com o relógio simulado.

Os testes do próprio crate não fazem parte do workspace; os do editor (`crates/editor/tests/git_gutter.rs`) e os da
barra (`crates/ui/tests/barra.rs`) cobrem as alterações.

## gpui-component 0.9.1

Origem: o pacote `gpui-component` 0.9.1 do crates.io (repositório `longbridge/gpui-kit`), parte do GPUI Kit 0.9.1.
Licença Apache-2.0 (`gpui-component/LICENSE-APACHE`). Trechos alterados levam `Orquestrador:`.

Alterações:

- Menus (`menu/popup_menu.rs`, `menu/menu_item.rs`, `menu/dropdown_menu.rs`) nestas medidas: itens de 26 px, texto de 13 px a 26 px da borda, raio de 4 px, sem
  espaço entre itens; menu com 4 px de folga, borda de 1 px, anel claro por fora, raio de 5 px e 220 px de largura
  mínima; separador de 1 px com 5 px de margem; ícone absoluto a 6 px da borda; submenu sem seta, encostado no menu e
  4 px acima; desabilitado em branco a 25% com opacidade de 50%; dropdown 6 px abaixo do gatilho.
- Tema (`theme/mod.rs`, `input/input.rs`): `Theme::selection_foreground` e `Theme::inactive_selection`, as cores do
  texto selecionado e da seleção sem foco repassadas ao `InputEditorStyle` do `gpui-base`.
- Dica (`tooltip.rs`): some quando o mouse aperta e quando um menu ou modal desenha no mesmo quadro
  (`marcar_sobreposicao`, chamado pelo `PopupMenu` e pela máscara de `orquestrador-ui`); a dica pendente do dono clicado
  nasce escondida (`registrar_clique`). Escondida, só volta num novo hover.
- Cursor (`button/button.rs`, `menu/menu_item.rs`): mão em todo `Button` interativo (antes só link e texto) e no item
  de menu habilitado com clique.
- Barra de rolagem (`theme/mod.rs`, `scrollbar_motion`): o `match` cobre o `ScrollbarMode::HoverArea` do `gpui-base`
  (entrada só esmaecendo).

## syntect 5.3.0

Origem: o pacote `syntect` 5.3.0 do crates.io (repositório `trishume/syntect`, commit
`e4670846ecf16d8832db6c43d531bec466214e27`), com os packdumps de `assets/` (o recurso `default-syntaxes` os usa).
Licença MIT (`syntect/LICENSE.txt`). Trechos alterados levam `Orquestrador:`.

Alterações, para as gramáticas TextMate convertidas do editor, que usam o `\G` (no Oniguruma, o início de cada busca):

- Cache de busca da linha (`parsing/parser.rs`, `search`): padrão com `\G` que ancora (`\G"`, `\G\[`) não entra no
  cache. O "não achou" guardado impedia a nova tentativa mais adiante na mesma linha: no TOML, as strings de um array ou
  de uma tabela inline viravam `invalid` e o vermelho seguia pelo resto do arquivo. O `(?!\G)` continua no cache.
- `(?!\G)` sozinho é compilado como `(?!\G)|\z` (`parsing/regex.rs`): sem isso nunca casa no fim da linha, e o contexto
  aberto para um comentário comia o primeiro caractere da linha seguinte.

Os testes do próprio crate não fazem parte do workspace; os do editor (`realce.rs` e `tests/shiki`) cobrem as
alterações.

## gpui-pre-windows 0.3.12

Origem: o pacote `gpui-pre-windows` 0.3.12 do crates.io (a plataforma Windows do `gpui-pre`). Licença Apache-2.0
(`gpui-pre-windows/LICENSE-APACHE`). Trechos alterados levam `Orquestrador:`.

Alteração: `WindowsPlatform::new` começa a criar os dispositivos DirectX numa thread (`DirectXDevices::preparar`), em
paralelo com o DirectWrite e a janela oculta; `attach_gpu` os recebe com `tomar_preparados`. Na abertura, ~80 ms dos
~170 ms do dispositivo deixam de somar (docs/desempenho-gpui.md).
