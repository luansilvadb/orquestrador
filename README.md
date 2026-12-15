# Orquestrador

![Orquestrador](screenshot-v4.png)

App nativo para Windows (Rust e GPUI) que põe CLIs de IA para trabalhar sobre a pasta de um projeto, de preferência um repositório Git. Um **orquestrador** conversa com você, lê o projeto e delega tarefas. Os **executores** recebem essas tarefas, cada um numa aba do painel, e trabalham na mesma pasta, em paralelo. Os CLIs `claude` e `codex` podem ocupar qualquer um dos dois papéis.

## Instalar

1. Baixe o instalador `Orquestrador_<versão>_x64-setup.exe` na [página da última release](https://github.com/luansilvadb/orquestrador/releases/latest) e execute-o. A instalação é por usuário, sem administrador.
2. Abra o app. Ele confere a versão e se atualiza sozinho quando há uma nova; depois instala ou atualiza os CLIs `claude` e `codex`.
3. Na primeira vez de cada CLI, faça o login pedido no terminal dele.

Requisitos:

- Windows 10 ou 11, 64 bits.
- Internet na abertura, para conferir o app e os CLIs.
- Conta no Claude e no ChatGPT para autenticar os CLIs. O app instala e atualiza os dois; a autenticação fica com você.
- Git (recomendado). Sem ele, o app abre a pasta, mas sem os recursos de Git.

## Usar

1. Escolha a pasta do projeto. Uma pasta fora de repositório também abre, sem os recursos de Git.
2. No painel do Orquestrador, à direita, clique em `Abrir terminal`, escolha ferramenta, modelo e esforço, e converse com ele até fechar o objetivo.
3. Quando ele delega, cada executor ganha uma aba. Os lotes rodam um de cada vez. Quando o lote termina, o app diz o que ele mudou no Git, roda a validação do projeto e, se o lote alterou arquivos, abre um executor revisor. Tudo isso volta sozinho ao orquestrador.
4. Os comandos de validação aparecem no diálogo de `Abrir terminal`, e o botão `Editar comandos` abre o arquivo deles (em `%LOCALAPPDATA%\orquestrador\validacao`, fora do projeto). Na primeira vez, o app preenche o arquivo pelo manifesto do projeto.
5. O orquestrador faz o commit pela ferramenta `commitar`, que leva só o que mudou nesta sessão.

> **Atenção:** os executores têm permissão total na pasta do projeto (Claude em `bypassPermissions`, Codex sem sandbox), e o orquestrador faz stage e commit dentro da alçada dele e consulta você antes de push. Abra só pastas em que você confia.

## Desenvolvimento

```powershell
cargo run -p orquestrador-app
cargo test --workspace
```

## Contribuir

- Mudanças nas permissões dos agentes pedem cuidado. As permissões ficam só em `cli.rs` e a regra de cada papel só em `roles.rs`.
- Para publicar uma versão, siga o checklist em [releases](releases/README.md).
