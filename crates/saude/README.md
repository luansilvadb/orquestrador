# orquestrador-saude

Tela Saúde: a lista do que dá para limpar no código sem mudar o que ele faz, achada pelo motor de `orquestrador_core::ide::saude`. É um backlog: cada linha é uma tarefa, com o que fazer e onde. Quem corrige é outro (um agente, com o texto copiado); a tela só mostra e copia.

Uma tarefa só entra com três condições: o motor tem certeza (na dúvida, não mostra), há uma ação concreta, e ele mesmo vê quando ela foi feita, relendo o código. Por isso não há como aceitar, manter ou marcar como resolvida: a tarefa feita sai sozinha.

## O contrato

O que a Saúde entrega é igual em toda linguagem. **Se uma linguagem recebe menos, o erro é do motor, e não da linguagem.**

| Etapa | O que toda linguagem entrega |
|---|---|
| APAGAR | a função, o método, o tipo, a constante, o campo e o arquivo que ninguém usa |
| JUNTAR | as funções iguais |
| SIMPLIFICAR | as funções que decidem demais |
| POLIR | as trocas certas de desempenho |

Calar um item por dúvida pode. Deixar de olhar um tipo de item, não.

Quem cobra é `crates/xtask/tests/contrato.rs`: o mesmo projeto escrito em cada linguagem, com a mesma lista esperada. A linguagem que não passa em tudo não entra. Para entrar, ela precisa de três coisas:

1. um compilador que diga com certeza de quem é cada nome;
2. o que ele não vê se reconhece, e conta como uso;
3. um juiz independente concorda com a lista, e projetos reais compilam e passam nos testes depois de apagar tudo o que ela aponta.

São três camadas, e só a primeira muda de forma: o compilador de cada linguagem relata fatos; as regras dela (`grafo/rust`, `grafo/ts`, `grafo/go`) dizem quem usa quem; e o julgamento é um só (`grafo/julgar.rs`).

## As etapas

Na ordem em que se limpa: não se junta o que vai para o lixo, nem se simplifica o que vai virar um só.

| Etapa | O que entra | Sai quando |
|---|---|---|
| APAGAR | A função, o método, o tipo, a constante ou o campo a que nenhum caminho leva a partir do começo do programa, segundo o compilador; e o arquivo que ninguém importa nem declara, se nenhum outro texto do projeto o cita. Em Rust, sem esperar pelo compilador, também a função cujo nome só aparece no projeto uma vez, contando textos e configurações. | some, ou passa a ser usada |
| JUNTAR | Funções livres iguais, a não ser pelo nome e pela forma de escrever, que usam as mesmas coisas em todos os arquivos. As só parecidas não entram. | resta uma |
| SIMPLIFICAR | Funções de complexidade 15 ou mais: 1 mais os `if`, laços, guardas, `&&` e `\|\|`. Um `match` ou `switch` inteiro conta 1. A ordem é a do arquivo que mais mudou nos últimos 30 dias. | fica abaixo de 15 |
| POLIR | A troca por algo que faz o mesmo com menos trabalho, só com as regras em que ela é certa e o que poupa cresce com os dados: as do Clippy em Rust (`clippy.rs`), do `go fix` em Go (`gofix.rs`) e do oxlint em TypeScript e JavaScript (`oxlint.rs`). | a ferramenta deixa de avisar |

Ficam fora os testes, exemplos e medições, o que um gerador escreveu, `vendor/` e `third_party/` na raiz, e o que o `.gitignore` ignora. O que é `pub` em Rust só entra em APAGAR se o projeto tem um programa e o pacote não é feito para ser publicado. As dependências sem uso ficam fora: quem as pede pode ser outra dependência.

O que só outro código para apagar usa também entra. O que só os testes usam entra quando eles não provam mais nada: se o teste alcança algo que fica, os dois ficam.

O campo entra quando ninguém o lê, mesmo que receba valor, e só se guarda um dado simples (número, texto): deixar de guardar os outros pode mudar o que o programa faz. O que está dentro de um tipo ou de um arquivo que sai inteiro não aparece à parte.

## Ferramentas

O fallow, os compiladores, o Clippy, o `go fix` e o oxlint rodam sozinhos, à parte, na primeira vez e quando muda o código que eles leem e ele para de mudar; nunca a cada rodada. O que não deu para verificar aparece abaixo da lista, com o motivo.

- O fallow e o compilador de TypeScript (o nativo, que não precisa de Node) são baixados do npm no primeiro projeto com TypeScript ou JavaScript, numa versão fixa e conferida pelo SHA-512, para `%LOCALAPPDATA%\orquestrador\ferramentas`. A telemetria do fallow fica desligada.
- O oxlint vem do mesmo jeito, da página de versões dele no GitHub (cerca de 7 MB). Roda com as regras da Saúde, e não com as do projeto.
- O compilador de TypeScript roda como servidor (LSP), com metade dos núcleos: a Saúde pergunta de quem é cada nome que aparece no código. Se há métodos públicos a julgar, ela também lê os tipos das bibliotecas, para saber que nomes elas pedem; os do Node, se o projeto não os tem, são baixados do npm do mesmo jeito. Nada do projeto é rodado nem escrito.
- Em Go, usa-se a biblioteca do compilador (`go/types`), que vem com o Go instalado: o `go run` roda um programa pequeno (`grafo/go/_grafo.go`), gravado na mesma pasta de ferramentas, que só lê o projeto e escreve o que o compilador viu; as regras ficam em Rust (`grafo/go/ligar.rs`). Como todo `go build`, ele baixa as dependências que faltarem, e a primeira vez as compila. O `go fix` só diz o que trocaria, sem escrever nada, e precisa do Go 1.26 ou mais novo.
- O compilador de Rust e o Clippy são os do Rust instalado. Compilam em `target/saude`, com metade dos núcleos: a primeira vez demora como um build do zero, e o segundo aproveita o que o primeiro compilou. Como todo build, rodam os `build.rs` do projeto.
- Para o compilador de Rust dizer quem usa quem, cada função, tipo, constante e campo ganha uma marca de obsoleto, numa cópia do código em `target/saude`; o do projeto não é tocado. O Cargo roda no projeto e chama o próprio executável do app no lugar do compilador, que troca cada arquivo pelo da cópia (`grafo/rust/compilador.rs`).

O compilador não vê tudo, e o que ele pode não ter visto conta como uso. Em Rust:

- o que só compila noutro sistema ou com outra configuração, a macro que ninguém chama, o exemplo da documentação e o pacote fora do workspace: cada nome que aparece neles;
- o método que cumpre um trait, o que tem um atributo que a Saúde não conhece (`#[no_mangle]`, `#[tauri::command]`) e o que um gerador escreveu;
- o campo de um tipo com outro `derive` além de `Debug`, `Clone`, `Copy` e `Default`: comparar ou gravar o tipo lê todos.

Em TypeScript e JavaScript:

- o nome num valor sem tipo (`any`), num texto ou num arquivo que o compilador não lê (`.vue`, `.html`, `.json`);
- tudo o que exporta o arquivo por onde o programa começa, o de um pacote feito para publicar, o que se traz inteiro (`import * as`, `import()`, `require`) e o que ninguém do programa importa, a não ser que o fallow saiba que ninguém usa;
- com um import que só se sabe rodando, toda aparição do nome;
- o `export default`, a constante cujo valor chama algo, a classe com decorador ou bloco estático, o que começa por `_` e o que um gerador escreveu;
- o método público com o nome de um que algum tipo pede, do projeto ou das bibliotecas, ou que outra classe também tem, enquanto a classe dele for usada: um objeto serve para tudo o que pede a forma dele;
- os métodos públicos da classe que vai parar na mão de quem está de fora: a que aparece no tipo do que um arquivo por onde se começa exporta (`plugins: [new MeuPlugin()]`), e tudo o que um pacote publicado alcança;
- os métodos públicos das classes a que chega uma biblioteca sem tipos, ou que falta instalar: não se sabe o que ela pede. Chega aos arquivos ligados por imports a quem a traz, e aos outros não;
- o método público de uma classe que herda de uma que não é do projeto, que pode ser quem o chama: o navegador chama o `connectedCallback` de um `HTMLElement`;
- o campo público: `JSON.stringify(x)` e `{ ...x }` o leem sem dizer o nome. O privado (`private` ou `#`) se julga sempre.

Em Go:

- o arquivo que só compila noutro sistema ou com outra marca (`//go:build`), as páginas e as configurações: cada nome que aparece neles, e o que as ordens `//go:generate`, `//go:linkname` e `//export` citam;
- o método com o nome de um que alguma interface pede, do projeto ou das bibliotecas, enquanto o tipo dele for usado; o que se exporta, se um texto do código o cita ou se o programa passa pelos métodos de um tipo sem dizer o nome;
- o campo com etiqueta (`json:"nome"`), e todos os de um tipo que se compara, serve de chave num mapa ou se converte noutro; se o tipo vira uma interface, os que começam por maiúscula;
- o pacote que ninguém importa, se algum texto o cita;
- a variável cujo valor chama algo, a função sem corpo e o que um gerador escreveu;
- o que exporta um módulo que se pode baixar (o nome dele começa por um domínio), se a raiz dele não é um programa. O que está em `internal` se julga sempre.

As constantes que se contam (`iota`) saem todas juntas ou nenhuma: tirar uma muda o valor das outras.

Se o projeto em Rust ou em Go não compila, ou se o código em Rust cita um arquivo que o Git ignora, a tela diz que não verificou.

## View

`TelaSaude` (`Entity` com `Render`):

- `TelaSaude::new(raiz: PathBuf, cx)`: `raiz` é a pasta do projeto. Uma tela por projeto.
- `definir_ativa(projeto_ativo, rota_aberta, window, cx)`: a análise é do projeto à vista e só começa com a rota aberta. Abrir a rota analisa na hora; daí em diante, a cada 1,5 s com a janela em foco e 10 s sem foco. Fechada, nenhuma análise começa. Com `projeto_ativo` falso, o estado é descartado.
- `cutucar()`: uma rodada já (lote terminado, arquivo salvo). Com a rota fechada, não analisa.

## Eventos (`EventoSaude`)

- `AbrirArquivo { caminho, linha, permanente }`: clique pede prévia, duplo clique pede aba permanente.
- `Copiar { texto, partida }`: quem trata põe o texto na área de transferência e passa a `partida` a `Core::registrar_saude`. Daí em diante o resultado de cada lote traz a seção `SAÚDE`: quantas tarefas copiadas saíram da lista, as que ficaram, as que apareceram e as decisões do projeto antes e depois. A soma é de decisões, e não de complexidades, para que dividir uma função não a mude.

Sem interface: `cargo xtask saude <pasta>` mostra a mesma lista. Os testes do que o compilador acha estão em `crates/xtask/tests/saude.rs`, porque precisam de um executável que faça o papel do app.
