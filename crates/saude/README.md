# orquestrador-saude

Tela Saúde: a lista do que dá para limpar no código sem mudar o que ele faz, achada pelo motor de `orquestrador_core::ide::saude`. É um backlog: cada linha é uma tarefa, com o que fazer e onde. Quem corrige é outro (um agente, com o texto copiado); a tela só mostra e copia.

Uma tarefa só entra com três condições: o motor tem certeza (na dúvida, não mostra), há uma ação concreta, e ele mesmo vê quando ela foi feita, relendo o código. Por isso não há como aceitar, manter ou marcar como resolvida: a tarefa feita sai sozinha.

## As etapas

Na ordem em que se limpa: não se junta o que vai para o lixo, nem se simplifica o que vai virar um só.

| Etapa | O que entra | Sai quando |
|---|---|---|
| APAGAR | O que ninguém usa. Em Rust, a função, a constante ou o campo a que nenhum caminho leva a partir do começo do programa, segundo o compilador; e, sem esperar por ele, a função cujo nome só aparece no projeto uma vez, contando textos e configurações. Em TypeScript e JavaScript, a função, a classe, o tipo ou a constante a que nenhum caminho leva, também segundo o compilador; e o arquivo que ninguém importa, segundo o [fallow](https://github.com/fallow-rs/fallow), se nenhum outro texto do projeto o cita. Em Go, não se verifica. | some, ou passa a ser usada |
| JUNTAR | Funções livres iguais, a não ser pelo nome e pela forma de escrever, que usam as mesmas coisas em todos os arquivos. As só parecidas não entram. | resta uma |
| SIMPLIFICAR | Funções de complexidade 15 ou mais: 1 mais os `if`, laços, guardas, `&&` e `\|\|`. Um `match` ou `switch` inteiro conta 1. A ordem é a do arquivo que mais mudou nos últimos 30 dias. | fica abaixo de 15 |
| POLIR | As regras de desempenho do Clippy em que a troca é certa (`clippy.rs`), só em Rust. | o Clippy deixa de avisar |

Ficam fora os testes, exemplos e medições, o que um gerador escreveu, `vendor/` e `third_party/` na raiz, e o que o `.gitignore` ignora. O que é `pub` em Rust só entra em APAGAR se o projeto tem um programa e o pacote não é feito para ser publicado. As dependências sem uso ficam fora: quem as pede pode ser outra dependência.

O julgamento é um só para toda linguagem (`grafo/julgar.rs`); cada uma só diz quem usa quem (`grafo/rust`, `grafo/ts`). O que só outro código para apagar usa também entra. O que só os testes usam entra quando eles não provam mais nada: se o teste alcança algo que fica, os dois ficam.

Em Rust, o campo entra quando recebe valor e ninguém o lê, e só se guarda um dado simples (número, texto, caminho, duração): soltar os outros pode fazer algo.

## Ferramentas

O fallow, os compiladores e o Clippy rodam sozinhos, à parte, na primeira vez e quando muda o código que eles leem e ele para de mudar; nunca a cada rodada. O que não deu para verificar aparece abaixo da lista, com o motivo.

- O fallow e o compilador de TypeScript (o nativo, que não precisa de Node) são baixados do npm no primeiro projeto com TypeScript ou JavaScript, numa versão fixa e conferida pelo SHA-512, para `%LOCALAPPDATA%\orquestrador\ferramentas`. A telemetria do fallow fica desligada.
- O compilador de TypeScript roda como servidor (LSP), com metade dos núcleos: a Saúde pergunta de quem é cada nome que aparece no código. Nada do projeto é rodado nem escrito.
- O compilador de Rust e o Clippy são os do Rust instalado. Compilam em `target/saude`, com metade dos núcleos: a primeira vez demora como um build do zero, e o segundo aproveita o que o primeiro compilou. Como todo build, rodam os `build.rs` do projeto.
- Para o compilador de Rust dizer quem usa quem, cada função, constante e campo ganha uma marca de obsoleto, numa cópia do código em `target/saude`; o do projeto não é tocado. O Cargo roda no projeto e chama o próprio executável do app no lugar do compilador, que troca cada arquivo pelo da cópia (`grafo/rust/compilador.rs`).

O compilador não vê tudo, e o que ele pode não ter visto conta como uso. Em Rust:

- o que só compila noutro sistema ou com outra configuração, a macro que ninguém chama, o exemplo da documentação e o pacote fora do workspace: cada nome que aparece neles;
- o método que cumpre um trait, o que tem um atributo que a Saúde não conhece (`#[no_mangle]`, `#[tauri::command]`) e o que um gerador escreveu;
- o campo de um tipo com outro `derive` além de `Debug`, `Clone`, `Copy` e `Default`: comparar ou gravar o tipo lê todos.

Em TypeScript e JavaScript:

- o nome num valor sem tipo (`any`), num texto ou num arquivo que o compilador não lê (`.vue`, `.html`, `.json`);
- tudo o que exporta o arquivo por onde o programa começa, o de um pacote feito para publicar, o que se traz inteiro (`import * as`, `import()`, `require`) e o que ninguém do programa importa, a não ser que o fallow saiba que ninguém usa;
- com um import que só se sabe rodando, toda aparição do nome;
- o `export default`, a constante cujo valor chama algo, a classe com decorador ou bloco estático, o que começa por `_` e o que um gerador escreveu.

As classes se julgam inteiras: um objeto serve para tudo o que pede a forma dele, e o compilador não diz quem chama cada método.

Se o projeto em Rust não compila, ou o código cita um arquivo que o Git ignora, a tela diz que não verificou.

## View

`TelaSaude` (`Entity` com `Render`):

- `TelaSaude::new(raiz: PathBuf, cx)`: `raiz` é a pasta do projeto. Uma tela por projeto.
- `definir_ativa(projeto_ativo, rota_aberta, window, cx)`: a análise é do projeto à vista e só começa com a rota aberta. Abrir a rota analisa na hora; daí em diante, a cada 1,5 s com a janela em foco e 10 s sem foco. Fechada, nenhuma análise começa. Com `projeto_ativo` falso, o estado é descartado.
- `cutucar()`: uma rodada já (lote terminado, arquivo salvo). Com a rota fechada, não analisa.

## Eventos (`EventoSaude`)

- `AbrirArquivo { caminho, linha, permanente }`: clique pede prévia, duplo clique pede aba permanente.
- `Copiar { texto, partida }`: quem trata põe o texto na área de transferência e passa a `partida` a `Core::registrar_saude`. Daí em diante o resultado de cada lote traz a seção `SAÚDE`: quantas tarefas copiadas saíram da lista, as que ficaram, as que apareceram e as decisões do projeto antes e depois. A soma é de decisões, e não de complexidades, para que dividir uma função não a mude.

Sem interface: `cargo xtask saude <pasta>` mostra a mesma lista. Os testes do que o compilador acha estão em `crates/xtask/tests/saude.rs`, porque precisam de um executável que faça o papel do app.
