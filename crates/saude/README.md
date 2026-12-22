# orquestrador-saude

Tela Saúde: as medidas de acoplamento e coesão por pasta, achadas pelo motor de `orquestrador_core::ide::saude`. Só mostra, sem veredito: não diz que há problema, não corrige nem sugere correção. Quem decide é a pessoa. As regras sem interface (ordem, textos, preferência) ficam em `logica`.

## O que se vê

- Aparece a pasta que depende de mais áreas que o limite (padrão 10, editável por projeto) e a que tem dois ou mais grupos de arquivos que não se importam. O limite é só um filtro do que se mostra.
- Ordem: pelo número de áreas, da maior à menor, e depois por caminho; a que só aparece pelos grupos vem depois das que passam do limite, pelo número de grupos.
- Linha da lista: o caminho e os números do que a fez aparecer (`Depende de 18 áreas · 2 grupos`).
- Detalhe: as seções Acoplamento e Coesão, cada uma com o número, o que ele conta e a lista. A linha de um grupo leva as palavras em comum (até três) e o caminho do item mais citado.
- Sem cor, ícone ou palavra de alerta.
- A exclusão de uma pasta se faz pelo clique direito nela na lista ou pelo `Excluir pasta…` da Configuração, que vale para qualquer pasta do projeto, apareça ela na lista ou não.

## View

`TelaSaude` (`Entity` com `Render` e `Focusable`):

- `TelaSaude::new(raiz: PathBuf, cx)`: `raiz` é a pasta do projeto. Uma tela por projeto.
- `definir_ativa(projeto_ativo, rota_aberta, window, cx)`: a análise é do projeto à vista e só começa com a rota aberta. Abrir a rota analisa na hora (o resultado anterior fica à vista até o novo chegar; sem ele, aparece o progresso); daí em diante, a cada 1,5 s com a janela em foco e 10 s sem foco. Fechada a rota, nenhuma análise começa, e a que está em curso termina e guarda o resultado. Com `projeto_ativo` falso, o estado da análise é descartado.
- `cutucar()`: uma rodada já (lote terminado, arquivo salvo). Com a rota fechada, não analisa.
- `envio_terminado(cx)`: o envio pedido por `AdicionarAoChat` acabou; o botão volta a valer.

A análise roda em tarefa de fundo; o `Analisador` guarda o estado entre as rodadas, e a tela só redesenha quando muda o que ela mostra. O `Adicionar ao Chat` e a seção `SAÚDE` do resultado do lote medem por conta própria no core, com a rota aberta ou não.

## Duas medidas

A área, a área comum e a palavra em comum escolhem o que a tela mostra. A linha `Partida` do texto do chat e a seção `SAÚDE` usam outra medida, a crua (`ide::saude::cru` no core), para que mover ou renomear um arquivo não pareça trabalho feito:

- `pastas externas`: as pastas reais de que se depende, também as comuns ao projeto. É só contexto: juntar arquivos numa pasta baixa o número.
- `nomes externos`: cada nome usado de fora, pelo lugar onde está definido (o arquivo em TypeScript e JavaScript, o módulo em Rust, o pacote em Go). As reexportações são seguidas até a definição (`export … from`, `export * as`, `pub use`), então passar os módulos por uma fachada não muda o número.
- `imports curinga`: os imports que trazem algo de fora sem dizer o nome (`use x::*`, `import . "x"`, `export * from`, o módulo inteiro passado como valor). O que vem por eles não entra nos `nomes externos`: nomes que caem com curingas que sobem podem ser só essa troca, sem nenhuma dependência a menos. O `use` de um enum (`use x::Erro::*`) conta como o nome dele.
- `grupos por import`: sem juntar por nome-base nem por palavra em comum. Pôr cada grupo na sua subpasta resolve, e o número cai.

A pasta enviada que mudou de lugar é procurada pelos arquivos dela, e as que passaram a aparecer na tela saem com os números crus. O que a medida crua não vê: o que alguém monta com o que importou (um objeto com os módulos dentro, como o de um `module.exports`, ou uma função que só chama outra) é um nome novo.

Preferência (o limite de áreas e as pastas excluídas, por projeto) na seção `saude` do `estado` (`PreferenciaSaude`).

## Eventos (`EventoSaude`)

- `AbrirArquivo { caminho, linha, coluna, permanente }`: coluna UTF-16 a partir de 1; clique pede prévia, duplo clique pede aba permanente.
- `AdicionarAoChat { config, violacoes }`: as pastas escolhidas e a configuração da análise na tela. Quem trata chama `Core::preparar_saude` fora da thread da interface, cola o texto no rascunho do Orquestrador, registra a `PartidaPendente` só se a colagem deu certo e chama `envio_terminado`.
- `Aviso(String)`: mensagem curta (cópia feita).

O aviso de pasta excluída, com o "Desfazer", a própria tela mostra (`orquestrador_ui::avisos`).
