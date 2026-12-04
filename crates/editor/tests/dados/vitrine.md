---
titulo: Vitrine do Preview
autor: orquestrador
tags: [markdown, preview, teste]
revisado: true
---

# Vitrine do Preview de Markdown

Arquivo de amostra com todas as construções que o Preview desenha. Serve de critério de aceite: nada aqui pode
aparecer como texto cru inesperado. Veja também a [seção de tabelas](#tabelas) e o [README](../../README.md).

## Sumário rápido

1. [Texto](#texto)
2. [Alertas](#alertas)
3. [Tabelas](#tabelas)
4. [Código](#código)
5. [Fórmulas](#fórmulas)
6. [Diagramas](#diagramas)
7. [HTML](#html)
8. [Notas de rodapé](#notas-de-rodapé)

## Texto

Parágrafo com **negrito**, *itálico*, ~~tachado~~, `código inline`, um [link externo](https://example.com) e uma
referência a `crates/editor/src/markdown.rs:42`. O texto corrido precisa ser confortável de ler por muito tempo, com
vários `chips` de `código` na `mesma` linha sem pesar.

> Citação simples, com **ênfase** e uma segunda linha
> que continua a mesma citação.

- Item de lista
  - Item aninhado com `código`
  - Outro item aninhado
- Último item

- [x] Tarefa feita
- [ ] Tarefa pendente com **negrito**

---

### Título de nível 3

#### Título de nível 4

##### Título de nível 5

## Alertas

> [!NOTE]
> Informação útil que o leitor deveria notar, mesmo passando os olhos.

> [!TIP]
> Uma dica para fazer melhor ou mais fácil.

> [!IMPORTANT]
> Informação essencial para o leitor ter sucesso.
>
> - Pode ter listas
> - E `código`

> [!WARNING]
> Conteúdo urgente que pede atenção imediata.

> [!CAUTION]
> Riscos ou consequências negativas de uma ação.

## Tabelas

Tabela larga, com uma coluna de texto longo, como as dos relatórios dos agentes:

| Proposta | Commit | Resumo |
| --- | --- | --- |
| P3 | `312484f` | `aguardar` prefere o lote mais recente já pronto; sem pronto, o mais recente ainda em andamento, e nunca um lote já entregue antes ao mesmo CLI. |
| P4 | `a8db843` | A espera só desiste com o dono comprovadamente morto ou o `owner` ausente por mais de 30 s, conferido no `heartbeat` do lote. |
| P5 | `265cb67` | `rename_retrying` (até 1 s) no hook, no `publish` e no `write_result`; `.tmp` órfão é apagado na próxima abertura do projeto. |

Tabela com muitas colunas e alinhamentos:

| Esquerda | Centro | Direita | Coluna 4 | Coluna 5 | Coluna 6 | Coluna 7 | Coluna 8 | Coluna 9 |
| :--- | :---: | ---: | --- | --- | --- | --- | --- | --- |
| a | b | 1,00 | **negrito** | *itálico* | [link](https://example.com) | ~~tachado~~ | `x` | fim |
| aa | bb | 22,50 | d | e | f | g | h | i |

Tabela pequena:

| Chave | Valor |
| --- | --- |
| modo | leitura |

## Código

```rust
fn main() {
    let saudacao = "olá";
    println!("{saudacao}, mundo");
}
```

```sh
cargo test -p orquestrador-editor
```

## Fórmulas

Inline: a energia é $E = mc^2$ e a soma é $\sum_{i=1}^{n} i = \frac{n(n+1)}{2}$. Preço em reais: custa $5 e $10,
e isso não é fórmula.

Em bloco:

$$
\int_0^1 x^2 \, dx = \frac{1}{3}
$$

## Diagramas

```mermaid
flowchart LR
    A[Orquestrador] -->|delegar| B(Executor 1)
    A -->|delegar| C(Executor 2)
    B --> D{Lote pronto?}
    C --> D
    D -->|sim| E[Relato]
    D -->|não| A
```

```mermaid
sequenceDiagram
    participant U as Usuário
    participant O as Orquestrador
    U->>O: pedido
    O-->>U: resposta
```

## HTML

Teclas: <kbd>Ctrl</kbd>+<kbd>F</kbd>. Fórmula química H<sub>2</sub>O e potência 2<sup>10</sup>.<br>
Quebra de linha acima e **markdown** em volta.

<details>
<summary>Detalhes recolhíveis</summary>

Conteúdo escondido com **markdown** dentro.

</details>

<p align="center"><strong>Parágrafo em HTML</strong> com <em>ênfase</em> e <code>código</code>.</p>

## Notas de rodapé

Uma afirmação com fonte[^1] e outra com nota nomeada[^nota].

[^1]: A primeira nota, com `código` e um [link](https://example.com).
[^nota]: Nota com nome em vez de número.
