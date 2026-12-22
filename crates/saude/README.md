# orquestrador-saude

Tela Saúde: as pastas com acoplamento alto ou coesão baixa, achadas pelo motor de `orquestrador_core::ide::saude`. Só reporta: não corrige nem sugere correção. As regras sem interface (ordem, textos, preferência) ficam em `logica`.

## View

`TelaSaude` (`Entity` com `Render` e `Focusable`):

- `TelaSaude::new(raiz: PathBuf, cx)`: `raiz` é a pasta do projeto. Uma tela por projeto.
- `definir_ativa(projeto_ativo, rota_aberta, window, cx)`: liga a análise do projeto à vista. Rodadas a cada 1,5 s com a janela em foco e a rota aberta, 10 s sem foco ou com a rota fechada. Com `projeto_ativo` falso, o estado da análise é descartado.
- `cutucar()`: uma rodada já (lote terminado, arquivo salvo).
- `violacoes()`: quantas pastas têm problema (o badge).
- `envio_terminado(cx)`: o envio pedido por `AdicionarAoChat` acabou; o botão volta a valer.

A análise roda em tarefa de fundo; o `Analisador` guarda o estado entre as rodadas, e a tela só redesenha quando muda o que ela mostra.

Preferência (limite de dependências e pastas excluídas, por projeto) na seção `saude` do `estado` (`PreferenciaSaude`).

## Eventos (`EventoSaude`)

- `AbrirArquivo { caminho, linha, coluna, permanente }`: coluna UTF-16 a partir de 1; clique pede prévia, duplo clique pede aba permanente.
- `AdicionarAoChat { config, violacoes }`: as violações escolhidas e a configuração da análise na tela. Quem trata chama `Core::preparar_saude` fora da thread da interface, cola o texto no rascunho do Orquestrador, registra a `PartidaPendente` só se a colagem deu certo e chama `envio_terminado`.
- `Violacoes`: o número de pastas com problema mudou.
- `Aviso(String)`: mensagem curta (cópia feita).

O aviso de pasta excluída, com o "Desfazer", a própria tela mostra (`orquestrador_ui::avisos`).
