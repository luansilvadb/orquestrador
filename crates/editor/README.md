# orquestrador-editor

Coluna central do editor (porte de `src/editor/` e `src/shared/file-tabs.tsx`/`file-tab-actions.ts`): até dois grupos de abas, editor de
texto do GPUI Kit com realce `syntect`/dark-plus, Markdown com Preview (busca, sumário, fórmulas e Mermaid), abrir rápido, formatação e recuperação de rascunhos.

## View

`AreaEditor` (`Entity` com `Render`, `Focusable`, `EventEmitter<EventoEditor>`).

- `instalar_recuperacao(Option<PathBuf>, cx)`: o arquivo da recuperação (`None`: só em memória), uma vez, antes do
  primeiro `AreaEditor::new`. O app passa `%LOCALAPPDATA%\orquestrador\editor-recuperacao.json`; o editor não tem arquivo padrão.
- `AreaEditor::new(projeto, window, cx)`: `projeto` é a raiz absoluta (vazia sem projeto). Recuperação no arquivo
  instalado, chave por projeto, com os limites e a validação de `workspace-store.ts`.
- `AreaEditor::com_armazenamento(projeto, Rc<RefCell<dyn armazem::Chaves>>, window, cx)`: outro armazenamento (testes).

### Métodos

| Método | O que faz |
| --- | --- |
| `abrir_arquivo(caminho, Abertura { permanente, linha, coluna, lado }, w, cx)` | Abre (prévia sem `permanente`), revela linha:coluna (1-based). Caminho relativo ou absoluto. |
| `abrir_ao_lado(caminho, Abertura, w, cx)` | Abre no grupo da direita. |
| `abrir_alvo(Alvo, Abertura, w, cx)` | Abre diff, commit, conflito ou arquivo com `doc_id`. |
| `novo_arquivo(w, cx)` | Arquivo > Novo (rascunho "Sem título-N"). |
| `salvar_ativa`, `salvar_ativa_como`, `salvar_tudo(w, cx, ao_fim)` | Arquivo > Salvar, Salvar como, Salvar tudo (`ao_fim` recebe se ficou tudo limpo). |
| `abrir_rapido(w, cx)` | Ctrl+P. |
| `fechar(Escopo, w, cx)`, `reabrir_fechada`, `dividir(id)`, `unir_grupos`, `ativar(id)` | Operações de aba. |
| `remapear(de, para, cx)`, `remover(&[caminhos], cx)` | Depois de renomear/mover e de excluir. |
| `nao_salvos()`, `descartar_tudo(w, cx)` | Guarda do fechamento da janela. |
| `caminho_nao_salvo(caminho)` | Há edição não salva na aba de arquivo ou no rascunho da aba de conflito. A bancada usa para bloquear o descarte no diff. |
| `arquivo_nao_salvo(caminho)` | Há edição não salva na aba de arquivo (o rascunho da aba de conflito não conta): a bancada usa para segurar a gravação da resolução. |
| `caminhos_abertos()`, `texto_selecionado(cx)`, `atualizar(w, cx)`, `gravar_recuperacao(cx)` | `openPaths`, `selectedText`, `refresh`, `flushRecovery`. |
| `definir_projeto`, `definir_ativo`, `definir_layout` | Projeto ativo, tela visível (liga a consulta ao disco de 2,5 s), layout opaco da bancada. |
| `definir_fabrica_conteudo(FabricaConteudo)` | Vista das abas de diff, commit, conflito e mídia (`Fn(&Alvo, &mut Window, &mut App) -> Option<AnyView>`). |
| `editor_de(caminho)`, `pares_sob_cursor(caminho, cx)` | Estado do editor do documento aberto e as caixas do par de colchetes sob o cursor (`par.rs`). |
| `colchetes_sem_par(caminho)` | Colchetes sob o cursor sem par, pintados de vermelho. |
| `definir_fonte_git(Arc<dyn FonteGutter>, cx)` | De onde vêm a base do Git e a gravação do índice do git gutter. Sem fonte não há marcadores. A bancada passa `gutter_git::FonteCore` com o `Core` do projeto: a gravação passa por `git_idle`, que a recusa com executor trabalhando ou outra operação do Git em curso. |
| `alteracoes_git(doc_id)`, `alteracao_aberta(doc_id)` | Blocos do Git do documento e o aberto. |
| `pre_carregar(caminho, w, cx)`, `pre_carregado(caminho)` | Pré-leitura: árvore e pesquisa chamam ao passar o mouse ou apertar o botão num arquivo. Lê o texto e carrega a gramática; abrir usa o resultado. Vence 5 s depois de pedida ou 3 s depois de pronta, com teto de 16 entradas; mídia e arquivo aberto ficam de fora. |
| `definir_rascunho_conflito(caminho, origem, texto, revisao, cx)`, `rascunho_conflito(caminho)` | Rascunho da aba de conflito: a bancada repassa cada `EventoConflito::Rascunho` (campo a campo) e a fábrica de conteúdo devolve o guardado (`armazem::RascunhoConflito`, convertido) ao criar a `VisaoConflito`. Sujo marca a aba, entra na recuperação e no "fechar com não salvos". |
| `ao_descartar_conflito(AoDescartarConflito)` | Chamado com o caminho quando o editor descarta o rascunho de um conflito: a bancada chama `VisaoConflito::carregar(true, ..)`. |

### Eventos (`EventoEditor`)

`AbaAtiva(Option<Alvo>)`, `Salvo`, `AtualizarGit` (também depois de preparar um bloco), `RevelarNoExplorer(caminho)`,
`Grupos(n)`, `RestaurarLayout(texto)`.

## Barras de rolagem

No estilo de `orquestrador_ui::barra`. A do editor (14 px) é o último filho da área, por cima do minimapa e das marcas
do Git (`BarraDoEditor`, que o conflito do `orquestrador-git` também usa). A embutida do Kit não serve: no editor central
ela ficaria escondida sob o minimapa. Preview, sumário, listas suspensas,
diálogos, blocos de código e fórmulas largas do Markdown têm a sua; a da tabela larga fica sempre à vista, na faixa
reservada embaixo dela.

## Git gutter (`gutter_git`)

Porte de `git-gutter.ts`, `git-hunk.ts` e `git-stage.ts`, com o cálculo do `orquestrador-hunks`. Buffer × HEAD dá os
blocos; buffer × índice diz se estão preparados. Na calha, entre os números e a dobra, barra de 3 px (cheia; só o
contorno no preparado) e triângulo 5×8 no apagado, nas cores do Dark Modern; na faixa da barra de rolagem (14 px à
direita, por cima do minimapa), as marcas a 60%; no minimapa, a faixa de 2 px. Clicar no marcador (ou Alt+F5,
Shift+Alt+F5, "Próxima/Anterior Alteração" do menu) abre o bloco: um widget entre as linhas, com altura reservada no
editor, as linhas antigas do HEAD em vermelho com a sintaxe do arquivo, as novas em verde e as ações Preparar/Tirar do
preparo, Restaurar (edição normal, Ctrl+Z desfaz), anterior/próxima (dando a volta) e fechar (também Esc). A base é lida ao
abrir, depois de gravar, a cada 2,5 s com a aba visível e logo depois de preparar; digitar recalcula na hora. Sem base
(sem fonte, rascunho, arquivo fora do projeto, não rastreado) ou acima de 200 000 caracteres, nada aparece.

## Módulos puros

`modelo` (workspace-model), `armazem` (workspace-store), `caminhos` (file-tab-actions), `linguagem`
(detecção igual à do Shiki), `realce` (tema dark-plus, colchetes; bloco cercado do Markdown só colore com a linguagem já carregada na sessão, como o Shiki), `formatar` (Prettier via dprint/malva/markup_fmt/pretty_yaml;
outros motores pelo core).

## Preview de Markdown

Feito para ler por muito tempo os artefatos que os agentes geram. O `Markdown` do Lobe UI 5.58 é a referência visual,
com Linear e Fluent UI como inspiração, e não um contrato: coluna de até 780 px, texto de 15 px em #d4d4d4 sobre
#0d0d0d (abaixo do branco puro, para cansar menos), títulos semibold com filete nos níveis 1 e 2, código em linha só
com um véu de fundo. O `TextView` do Kit (`gpui_kit::base`) desenha o fluxo com seleção e cópia; o resto fica em
`markdown/`:

- `blocos`: código (`Snippet` até 32 caracteres e `Highlighter` com copiar e linguagem no hover, realce com
  `assets/lobe-theme.json`), diagramas Mermaid, tarefas (só leitura), imagens e tabelas. A tabela fica na largura do
  conteúdo, uma linha por célula; quando não cabe, mostra a barra horizontal sempre visível e um degradê no lado em que
  há mais conteúdo. A roda sobre a barra, ou Shift+roda em qualquer ponto, rola para o lado; a roda vertical no corpo
  continua rolando o documento, e a barra que passa sob o cursor durante a rolagem da página não toma a roda.
- `extras`: alertas do GitHub (`> [!NOTE]`, `TIP`, `IMPORTANT`, `WARNING`, `CAUTION`) como superfícies do `TextView`;
  notas de rodapé com número pela ordem da primeira referência, sobrescrito que leva à nota e número da nota que volta
  à referência; frontmatter YAML como tabela de propriedades; fórmulas `$...$` e `$$...$$` com o RaTeX (KaTeX em Rust
  puro, SVG só de contornos com as fontes KaTeX embutidas; `$5 e $10` continua texto, pela regra do Pandoc);
  diagramas Mermaid com o merman (tema escuro, rótulos em `<text>` pelo `resvg_safe`; o largo encolhe para caber; o
  que não desenha cai no bloco de código com o motivo). SVGs ficam em cache pela fonte.
- `navegacao`: funções puras do sumário (títulos ATX e âncoras com o sufixo `-1` dos repetidos, como no GitHub), da
  busca (sem caixa e sem acento), das notas e da fonte que o Preview desenha: `<kbd>`, `<sup>` e `<sub>` viram código em
  linha marcado que o plugin desenha como tecla, sobrescrito e subscrito; `<br>` no fim da linha vira quebra forçada;
  `<details>` na coluna 0 vira um bloco com contorno e o resumo em negrito (sempre aberto). O resto do HTML segue o
  parser do Kit.
- `vista`: a entidade `Previa` de cada aba (a `AreaEditor` guarda uma por aba; rolagem, busca e sumário sobrevivem à
  troca Preview/Markdown). Busca com Ctrl+F (o texto selecionado vira o termo), Enter/F3 e Shift+Enter/Shift+F3, Esc
  fecha; os achados são pintados também dentro de tabelas, código e tarefas. Sumário com Ctrl+Shift+O, encaixado à
  direita, aberto ou fechado para a sessão toda. Seguir uma âncora, nota ou item do sumário guarda a posição e mostra
  "Voltar" (Alt+←). A lupa e o sumário também ficam na linha do breadcrumb, ao lado de "Preview | Markdown".

Links http(s) abrem no navegador; relativos, no editor; âncoras rolam até o título. Imagens relativas ao `.md` vêm do
disco; http(s) pela URL. O realce de código interno do crate (`pub(crate)`) continua colorindo com dark-plus os `TextView` de fora
do Preview. `tests/dados/vitrine.md` reúne todas as construções e é a amostra para conferir o Preview no app.

## Dados gerados

Ficam versionados.

- `assets/linguagens.json` (detecção de linguagem): `bundledLanguagesInfo` do Shiki, `linguist-languages` e
  `@codemirror/language-data`.
- `assets/dark-plus.json`: `colors` e `tokenColors` de `shiki/themes/dark-plus`.
- `assets/gramaticas/*.sublime-syntax`: gramáticas TextMate do `@shikijs/langs` 4.5.0 convertidas mecanicamente
  (`begin`/`end` viram `push` com `meta_scope`, `while` vira `pop` na linha que não casa, `repository` vira contextos,
  escopos cortados em 8 átomos, limite do `syntect`; `bat` e `gdscript` também). Só onde a conversão acerta mais que o `two-face`: c, cpp, csharp,
  go, html, php, shellscript e vue continuam com o `two-face`. `assets/sintaxes.packdump` é o conjunto `two-face` +
  convertidas já ligado (carrega em ~20 ms); depois de mudar as gramáticas: `cargo test -p orquestrador-editor --lib
  gerar_sintaxes -- --ignored` (o teste `packdump_em_dia_com_as_gramaticas` acusa o esquecimento).

## Cores comparadas com o Shiki

`tests/shiki/amostra.<ext>` e `.cores` (cor de cada token do `codeToTokensBase` dark-plus, gerada uma vez; em
`amostra.toml.cores`, da linha 18 em diante, escrita à mão) medem a fração de caracteres visíveis, fora colchetes, com a
cor esperada. Atual (antes da conversão): ts 100 (97,6), tsx 100,
js 100 (81,0), jsx 100 (85,1), json 100 (54,7), css 100 (80,9), scss 98,7 (91,9), html 93,5, md 93,4 (82,1), rs 100
(60,6), py 100 (83,8), go 86,9, java 94,9 (68,4), c 93,9, cpp 72,0, cs 77,0, sh 76,5, ps1 100, yaml 100 (97,4), toml
100 (67,6), sql 100 (89,4), xml 100 (97,7), php 90,0, rb 96,9 (74,0), kt 84,2 (72,4), swift 74,8 (71,9), lua 98,3
(88,6), dart 100 (98,1), vue 88,9. O teste `cores_iguais_as_do_shiki` exige esses valores; `SHIKI_DETALHE=<ext>` lista
as diferenças.
