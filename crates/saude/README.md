# orquestrador-saude

Tela Saúde: as medidas de acoplamento, coesão e complexidade × mudança por pasta, achadas pelo motor de `orquestrador_core::ide::saude`. Funciona como um backlog: o item entra na lista por uma regra igual para todas as pastas e sai quando deixa de cair nela. Não há como aceitar ou arquivar um item: quem reconhece que ele foi corrigido é a própria regra. A tela não corrige nem sugere correção: copia as medidas para um agente trabalhar nelas. As regras sem interface (ordem, textos, preferência) ficam em `logica`.

## O que se vê

- Aparece a pasta que destoa das outras pelo número de áreas de que depende, a que tem dois ou mais grupos de arquivos que não se importam e a que tem função complexa que muda muito. Os dois limites (áreas e complexidade × mudança) são só um filtro do que se mostra e saem do próprio projeto (ver Limites automáticos).
- Ordem: pelo número de áreas, da maior à menor, e depois por caminho; a que só aparece pelos grupos vem depois das que passam do limite, pelo número de grupos; no fim, a que só aparece pelas funções, pela maior conta.
- Linha da lista: o caminho e os números do que a fez aparecer (`Depende de 18 áreas · 2 grupos · 1 função complexa que muda`).
- Detalhe: as seções Acoplamento, Coesão e Complexidade × mudança, cada uma com o número, o que ele conta e a lista. A linha de um grupo leva as palavras em comum (até três) e o caminho do item mais citado; a de uma função, a conta (`27 × 13 = 351`), o lugar e a data em que ela nasceu.
- Lista vazia: diz o que foi verificado, medida por medida, com o que não pôde ser avaliado e o que a tela não verifica. Nunca diz que não há nada a melhorar.
- Sem cor, ícone ou palavra de alerta.
- `Copiar tudo`, no cabeçalho, põe na área de transferência as medidas de todas as pastas da lista; `Copiar`, no detalhe e no clique direito, as de uma. O texto serve para qualquer agente, e o Orquestrador não precisa estar aberto.
- A exclusão de uma pasta se faz pelo clique direito nela na lista ou pelo `Excluir pasta…` da Configuração, que vale para qualquer pasta do projeto, apareça ela na lista ou não.

## View

`TelaSaude` (`Entity` com `Render` e `Focusable`):

- `TelaSaude::new(raiz: PathBuf, cx)`: `raiz` é a pasta do projeto. Uma tela por projeto.
- `definir_ativa(projeto_ativo, rota_aberta, window, cx)`: a análise é do projeto à vista e só começa com a rota aberta. Abrir a rota analisa na hora (o resultado anterior fica à vista até o novo chegar; sem ele, aparece o progresso); daí em diante, a cada 1,5 s com a janela em foco e 10 s sem foco. Fechada a rota, nenhuma análise começa, e a que está em curso termina e guarda o resultado. Com `projeto_ativo` falso, o estado da análise é descartado.
- `cutucar()`: uma rodada já (lote terminado, arquivo salvo). Com a rota fechada, não analisa.
- `copia_terminada(cx)`: a cópia pedida por `Copiar` acabou; o botão volta a valer.

A análise roda em tarefa de fundo; o `Analisador` guarda o estado entre as rodadas, e a tela só redesenha quando muda o que ela mostra. O `Copiar` e a seção `SAÚDE` do resultado do lote medem por conta própria no core, com a rota aberta ou não.

## Limites automáticos

Os dois limites saem do projeto (`ide::saude::calibragem`) e não se ajustam na tela.

- Áreas: passa a pasta que destoa das outras, pela cerca de Tukey (o terceiro quartil mais uma vez e meia a distância entre ele e o primeiro), e no máximo cinco. Se nenhuma destoa, nenhuma aparece, e corrigir uma não chama a seguinte para o lugar dela. Com cinco pastas ou menos não há com o que comparar, e aparece a que depende de mais de uma área.
- O que só os testes usam não conta como dependência da pasta, nem da área, do comum ou do limite: não é do que ela faz. Teste é o mesmo que na complexidade: os arquivos e as pastas de teste ou story pelo nome e, em Rust, o que está sob `#[cfg(test)]`. O arquivo que usa a mesma coisa nos testes e fora deles continua a contar. Os grupos de arquivos ainda veem os testes, e o diagnóstico diz quantas dependências ficaram de fora.
- A pasta que monta o projeto não aparece pelas áreas: a de um pacote de que nada fora dele depende (o aplicativo) e o `src` dele. Ligar as partes é o papel dela, e o que muda ali não chega a mais ninguém. O diagnóstico diz quais são e com quantas áreas.
- Complexidade × mudança: o que deixa a lista com até 10 pastas, nunca abaixo de 45, a conta de uma função com os dois mínimos, 15 × 3.
- A pasta com dois ou mais grupos aparece sempre, e a lista pode passar de 10.
- `vendor/` e `third_party/`, na raiz do projeto, saem da análise sozinhas. Aparecem nas pastas excluídas e podem voltar por ali.
- O limite travado numa versão anterior é ignorado.

## Complexidade × mudança

Uma função aparece com as três coisas juntas: complexidade 15 ou mais, 3 ou mais commits que a mudaram nos últimos 30 dias, desde a última simplificação, e complexidade × mudanças a partir do limite.

- Complexidade: 1 mais as decisões (os `if`, os laços, os braços, as condições). A closure conta na função em volta; os testes ficam fora.
- Mudança: o commit em que a função sai diferente. Formatar, comentar, mover ou mexer no resto do arquivo não conta, nem o merge. Trocar o nome ou o arquivo não zera a conta: ela é seguida pela semelhança do texto.
- Simplificação: a mudança que tira um décimo ou mais da complexidade da função. A conta recomeça dali: a função corrigida sai da lista, mesmo que ainda seja complexa, e só volta se mudar mais 3 vezes. Vale já no disco, antes do commit. Tirar menos que isso é uma mudança como as outras. Em 23/12/2026, nos históricos do excalidraw, do nushell, do vite e do undici, as quedas foram de até 7% (um `if` a menos no meio de outra mudança) ou de 12% para cima.
- Roda depois e à parte, em tarefa de fundo: a lista aparece antes, com o aviso de que o histórico está sendo lido. O que já se leu vale por commit, e a rodada sem commit novo não relê nada.
- Sem histórico (fora do Git, sem commits, clone raso que não cobre os 30 dias, clone parcial), a tela diz o motivo no lugar do resultado. No clone raso que cobre os 30 dias, a função mais antiga que ele sai como `já existia em …`.

No texto copiado e na seção `SAÚDE` vão as decisões, sem a frequência, que não muda no meio de um lote: a maior função, a soma da pasta, a do projeto, as que estão em macros, as funções novas e quantas delas são chamadas uma vez só (fora as que dividem o nome com outra do projeto, porque não se sabe de qual é a chamada). A soma é de decisões, e não de complexidades, para que dividir uma função não a mude. O que ela não vê: trocar um `if` por um método que faz o mesmo (`.then()`, `.filter()`) a diminui sem simplificar nada.

Limites conhecidos:

- Tirar um pedaço da função para outra também a simplifica, porque a conta é de cada função. Quem mostra que as decisões só mudaram de lugar é a soma da pasta, no texto copiado.
- Cada commit conta igual, mude ele uma linha ou a função inteira. Uma função que só acompanha um tipo comum, uma linha por vez, pode subir na lista sem ser a mais preocupante. Exemplo, em 22/12/2026: `Go::ligacoes` (22 × 8 = 176) e `Ts::ligacoes` (21 × 8 = 168) mudaram nos mesmos 8 commits, e a de Go só acompanhou o tipo comum em 5 deles, a de TS em 3. Sem esses, a de Go sairia da lista (22 × 3 = 66) e a de TS ficaria (21 × 5 = 105).
- Funções que mudam juntas podem seguir o mesmo contrato, e não ser cópia uma da outra. É o caso dessas duas: preenchem o mesmo tipo (`Ligacao`), cada uma com as regras da sua linguagem. A lista não diz qual dos dois é; para saber, é preciso ler as mudanças.

## Duas medidas

A área, a área comum e a palavra em comum escolhem o que a tela mostra. A linha `Partida` do texto copiado e a seção `SAÚDE` usam outra medida, a crua (`ide::saude::cru` no core), para que mover ou renomear um arquivo não pareça trabalho feito:

- `pastas externas`: as pastas reais de que se depende, também as comuns ao projeto e as que só os testes usam. É só contexto: juntar arquivos numa pasta baixa o número.
- `nomes externos`: cada nome usado de fora, pelo lugar onde está definido (o arquivo em TypeScript e JavaScript, o módulo em Rust, o pacote em Go). As reexportações são seguidas até a definição (`export … from`, `export * as`, `pub use`), então passar os módulos por uma fachada não muda o número.
- `imports curinga`: os imports que trazem algo de fora sem dizer o nome (`use x::*`, `import . "x"`, `export * from`, o módulo inteiro passado como valor). O que vem por eles não entra nos `nomes externos`: nomes que caem com curingas que sobem podem ser só essa troca, sem nenhuma dependência a menos. O `use` de um enum (`use x::Erro::*`) conta como o nome dele.
- `grupos por import`: sem juntar por nome-base nem por palavra em comum. Pôr cada grupo na sua subpasta resolve, e o número cai.

A pasta copiada que mudou de lugar é procurada pelos arquivos dela, e as que passaram a aparecer na tela saem com os números crus. O que a medida crua não vê: o que alguém monta com o que importou (um objeto com os módulos dentro, como o de um `module.exports`, ou uma função que só chama outra) é um nome novo.

Preferência (as pastas excluídas, por projeto) na seção `saude` do `estado` (`PreferenciaSaude`).

## Eventos (`EventoSaude`)

- `AbrirArquivo { caminho, linha, coluna, permanente }`: coluna UTF-16 a partir de 1; clique pede prévia, duplo clique pede aba permanente.
- `Copiar { config, violacoes }`: as pastas escolhidas e a configuração da análise na tela, com os limites que valeram. Quem trata chama `Core::preparar_saude` fora da thread da interface, põe o texto na área de transferência, registra a `PartidaPendente` e chama `copia_terminada`. Daí em diante o resultado de cada lote traz a seção `SAÚDE` dessas pastas, tenha o texto sido colado no Orquestrador ou não.
- `Aviso(String)`: mensagem curta (caminho ou diagnóstico copiado).

O aviso de pasta excluída, com o "Desfazer", a própria tela mostra (`orquestrador_ui::avisos`).
