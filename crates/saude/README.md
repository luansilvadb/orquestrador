# orquestrador-saude

Tela Saúde: as medidas de acoplamento, coesão e complexidade × mudança por pasta, achadas pelo motor de `orquestrador_core::ide::saude`. Mostra também o que piorou desde a referência. Fora isso, sem veredito: não diz que há problema, não corrige nem sugere correção. Quem decide é a pessoa. As regras sem interface (ordem, textos, preferência) ficam em `logica`.

## O que se vê

- Aparece a pasta com algo que piorou desde a referência, a que depende de mais áreas que o limite, a que tem dois ou mais grupos de arquivos que não se importam e a que tem função complexa que muda muito. Os dois limites (áreas e complexidade × mudança) são só um filtro do que se mostra e saem do próprio projeto (ver Limites automáticos).
- Ordem: primeiro as que pioraram; em cada parte, pelo número de áreas, da maior à menor, e depois por caminho; a que só aparece pelos grupos vem depois das que passam do limite, pelo número de grupos; no fim, a que só aparece pelas funções, pela maior conta.
- Linha da lista: o caminho e os números do que a fez aparecer (`1 medida piorou · Depende de 18 áreas · 2 grupos · 1 função`).
- Detalhe: as seções Piorou desde a referência, Acoplamento, Coesão e Complexidade × mudança, cada uma com o número, o que ele conta e a lista. A linha de um grupo leva as palavras em comum (até três) e o caminho do item mais citado; a de uma função, a conta (`27 × 13 = 351`), o lugar e a data em que ela nasceu.
- Lista vazia: diz o que foi verificado, medida por medida, com o que não pôde ser avaliado e o que a tela não verifica. Nunca diz que não há nada a melhorar.
- Sem cor, ícone ou palavra de alerta.
- A exclusão de uma pasta se faz pelo clique direito nela na lista ou pelo `Excluir pasta…` da Configuração, que vale para qualquer pasta do projeto, apareça ela na lista ou não.

## View

`TelaSaude` (`Entity` com `Render` e `Focusable`):

- `TelaSaude::new(raiz: PathBuf, cx)`: `raiz` é a pasta do projeto. Uma tela por projeto.
- `definir_ativa(projeto_ativo, rota_aberta, window, cx)`: a análise é do projeto à vista e só começa com a rota aberta. Abrir a rota analisa na hora (o resultado anterior fica à vista até o novo chegar; sem ele, aparece o progresso); daí em diante, a cada 1,5 s com a janela em foco e 10 s sem foco. Fechada a rota, nenhuma análise começa, e a que está em curso termina e guarda o resultado. Com `projeto_ativo` falso, o estado da análise é descartado.
- `cutucar()`: uma rodada já (lote terminado, arquivo salvo). Com a rota fechada, não analisa.
- `envio_terminado(cx)`: o envio pedido por `AdicionarAoChat` acabou; o botão volta a valer.

A análise roda em tarefa de fundo; o `Analisador` guarda o estado entre as rodadas, e a tela só redesenha quando muda o que ela mostra. O `Adicionar ao Chat` e a seção `SAÚDE` do resultado do lote medem por conta própria no core, com a rota aberta ou não.

## Referência

O limite de cada pasta e de cada função é o melhor valor que ela já teve num commit (`ide::saude::referencia` no core). Na primeira análise é o valor do dia, e a partir daí qualquer piora, mesmo de 1, aparece até ser desfeita ou aceita.

- O que conta como piora: da função, a complexidade, também a que está em macros; da pasta, os `nomes externos`, os `imports curinga` e os `grupos por import` (de um para dois ou mais).
- Só informação: as áreas, que mudam sem ninguém tocar na pasta, porque o que é comum depende do projeto inteiro; e a soma de decisões, que sobe com qualquer código novo.
- O limite desce sozinho, com a melhora que está num commit, e nunca sobe sozinho. Sobe com o `Aceitar` da linha; nas pastas de cima, sobe o mesmo tanto.
- Item novo: a função aparece a partir de 15; a pasta, acima da pior entre as outras, fora a que junta o app (a que depende de mais pastas). Enquanto passa disso, não ganha limite próprio.
- Mover e renomear levam o limite: a função é seguida pela semelhança do texto, e a pasta, pelos arquivos dela.
- Outro branch: vale a melhora que está no passado do commit aberto. Num commit de antes da referência não se compara, e a tela diz isso.
- Excluir uma pasta não esconde a piora das outras. Reincluir uma que sempre esteve fora recomeça os limites das pastas, porque aqueles números nunca foram medidos. Pelo mesmo motivo, as funções que já existiam nela ficam com o valor de agora como limite. Vale o que existia no commit do último registro que a referência fez com a pasta fora. Uma função criada depois desse registro aparece como nova, mesmo que a pasta ainda estivesse excluída. Sem Git não se sabe quais já existiam: todas ficam com o valor de agora, e só na primeira comparação em que a pasta entra.

Fica num arquivo por projeto, fora dele, em `saude/` ao lado do `interface.json`. Apagar o arquivo recomeça a referência. Ela só anda com a rota Saúde aberta: melhorar e piorar com a rota fechada, entre uma análise e outra, não deixa rastro. Sem Git, o limite não desce.

O que a referência não vê:

- a função quase toda reescrita ao mesmo tempo que muda de nome ou de arquivo, e a pasta movida com a maior parte dos arquivos mudada: contam como novas;
- um `if` trocado por um método que faz o mesmo (`.then()`, `.filter()`);
- dependências escondidas atrás de um objeto ou de uma função que só as repassa.

## Limites automáticos

Sem ninguém travar nada, os dois limites saem do projeto para a lista ter de 5 a 10 pastas, com a complexidade × mudança nunca abaixo de 45 (`ide::saude::calibragem`). Num projeto pequeno a lista pode ter menos. O que piorou e o que tem dois ou mais grupos aparece sempre, e pode passar de 10.

- Na Configuração, `Avançado` trava um limite num número ou o devolve ao automático.
- `vendor/` e `third_party/`, na raiz do projeto, saem da análise sozinhas. Aparecem nas pastas excluídas e podem voltar por ali.
- O limite gravado por uma versão anterior vira trava, a não ser que fosse o padrão dela (10 e 100).

## Complexidade × mudança

Uma função aparece com as três coisas juntas: complexidade 15 ou mais, 3 ou mais commits que a mudaram nos últimos 30 dias, e complexidade × mudanças a partir do limite.

- Complexidade: 1 mais as decisões (os `if`, os laços, os braços, as condições). A closure conta na função em volta; os testes ficam fora.
- Mudança: o commit em que a função sai diferente. Formatar, comentar, mover ou mexer no resto do arquivo não conta, nem o merge. Trocar o nome ou o arquivo não zera a conta: ela é seguida pela semelhança do texto.
- Roda depois e à parte, em tarefa de fundo: a lista aparece antes, com o aviso de que o histórico está sendo lido. O que já se leu vale por commit, e a rodada sem commit novo não relê nada.
- Sem histórico (fora do Git, sem commits, clone raso que não cobre os 30 dias, clone parcial), a tela diz o motivo no lugar do resultado. No clone raso que cobre os 30 dias, a função mais antiga que ele sai como `já existia em …`.

No texto do chat e na seção `SAÚDE` vão as decisões, sem a frequência, que não muda no meio de um lote: a maior função, a soma da pasta, a do projeto, as que estão em macros, as funções novas e quantas delas são chamadas uma vez só (fora as que dividem o nome com outra do projeto, porque não se sabe de qual é a chamada). A soma é de decisões, e não de complexidades, para que dividir uma função não a mude. O que ela não vê: trocar um `if` por um método que faz o mesmo (`.then()`, `.filter()`) a diminui sem simplificar nada.

Limites conhecidos:

- Cada commit conta igual, mude ele uma linha ou a função inteira. Uma função que só acompanha um tipo comum, uma linha por vez, pode subir na lista sem ser a mais preocupante. Exemplo, em 22/12/2026: `Go::ligacoes` (22 × 8 = 176) e `Ts::ligacoes` (21 × 8 = 168) mudaram nos mesmos 8 commits, e a de Go só acompanhou o tipo comum em 5 deles, a de TS em 3. Sem esses, a de Go sairia da lista (22 × 3 = 66) e a de TS ficaria (21 × 5 = 105).
- Funções que mudam juntas podem seguir o mesmo contrato, e não ser cópia uma da outra. É o caso dessas duas: preenchem o mesmo tipo (`Ligacao`), cada uma com as regras da sua linguagem. A lista não diz qual dos dois é; para saber, é preciso ler as mudanças.

## Duas medidas

A área, a área comum e a palavra em comum escolhem o que a tela mostra. A linha `Partida` do texto do chat e a seção `SAÚDE` usam outra medida, a crua (`ide::saude::cru` no core), para que mover ou renomear um arquivo não pareça trabalho feito:

- `pastas externas`: as pastas reais de que se depende, também as comuns ao projeto. É só contexto: juntar arquivos numa pasta baixa o número.
- `nomes externos`: cada nome usado de fora, pelo lugar onde está definido (o arquivo em TypeScript e JavaScript, o módulo em Rust, o pacote em Go). As reexportações são seguidas até a definição (`export … from`, `export * as`, `pub use`), então passar os módulos por uma fachada não muda o número.
- `imports curinga`: os imports que trazem algo de fora sem dizer o nome (`use x::*`, `import . "x"`, `export * from`, o módulo inteiro passado como valor). O que vem por eles não entra nos `nomes externos`: nomes que caem com curingas que sobem podem ser só essa troca, sem nenhuma dependência a menos. O `use` de um enum (`use x::Erro::*`) conta como o nome dele.
- `grupos por import`: sem juntar por nome-base nem por palavra em comum. Pôr cada grupo na sua subpasta resolve, e o número cai.

A pasta enviada que mudou de lugar é procurada pelos arquivos dela, e as que passaram a aparecer na tela saem com os números crus. O que a medida crua não vê: o que alguém monta com o que importou (um objeto com os módulos dentro, como o de um `module.exports`, ou uma função que só chama outra) é um nome novo.

Preferência (os limites travados e as pastas excluídas, por projeto) na seção `saude` do `estado` (`PreferenciaSaude`).

## Eventos (`EventoSaude`)

- `AbrirArquivo { caminho, linha, coluna, permanente }`: coluna UTF-16 a partir de 1; clique pede prévia, duplo clique pede aba permanente.
- `AdicionarAoChat { config, violacoes }`: as pastas escolhidas e a configuração da análise na tela, com os limites que valeram. Quem trata chama `Core::preparar_saude` fora da thread da interface, cola o texto no rascunho do Orquestrador, registra a `PartidaPendente` só se a colagem deu certo e chama `envio_terminado`.
- `Aviso(String)`: mensagem curta (cópia feita, piora aceita).

O aviso de pasta excluída, com o "Desfazer", a própria tela mostra (`orquestrador_ui::avisos`).
