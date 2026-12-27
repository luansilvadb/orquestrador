# Orquestrador

![Orquestrador](screenshot.png)

App nativo para Windows (Rust e GPUI) que põe CLIs de IA para trabalhar sobre a pasta de um projeto, de preferência um repositório Git. Um **orquestrador** conversa com você, lê o projeto e delega tarefas. Os **executores** recebem essas tarefas, cada um numa aba do painel, e trabalham em paralelo. Os CLIs `claude` e `codex` podem ocupar qualquer um dos dois papéis.

## Instalar

1. Baixe o instalador `OrquestradorApp-win-Setup.exe` na [página da última release](https://github.com/luansilvadb/orquestrador/releases/latest) e execute-o. A instalação é por usuário, sem administrador.
2. Abra o app. Ele confere a versão e, quando há uma nova, a baixa, instala e reabre sozinho; depois instala ou atualiza os CLIs `claude` e `codex`. Se a atualização falhar, o uso fica bloqueado até ela dar certo.
3. Na primeira vez de cada CLI, faça o login pedido no terminal dele.

Requisitos:

- Windows 10 ou 11, 64 bits.
- Internet na abertura, para conferir o app e os CLIs.
- Conta no Claude e no ChatGPT para autenticar os CLIs. O app instala e atualiza os dois; a autenticação fica com você.
- Git (recomendado). Sem ele, o app abre a pasta, mas sem os recursos de Git.

## Usar

1. Escolha a pasta do projeto. Uma pasta fora de repositório também abre, sem os recursos de Git.
2. No painel do Orquestrador, à direita, clique em `Abrir terminal`, escolha ferramenta, modelo e esforço, e converse com ele até fechar o objetivo.
3. Quando ele delega, o lote entra na esteira e cada executor ganha uma aba, com o assunto dele; quem espera memória livre aparece ali na fila. Os lotes rodam ao mesmo tempo, conforme a memória da máquina, cada um na própria cópia do projeto (`git worktree`): dá para seguir conversando e delegar outra ideia sem esperar a tarefa longa. Numa pasta sem Git não há cópia, e eles rodam um de cada vez.
4. Quando o lote termina, o app junta o que mudou na pasta do projeto, roda a validação que o manifesto sugere, abre um executor corretor quando ela falha (até duas tentativas), leva o resultado para a pasta, sem commit, e abre um executor revisor. O que falha na validação ou conflita não entra: fica guardado na cópia, e o orquestrador resolve. Tudo isso volta sozinho a ele.
5. Nas abas da direita está o que ainda não terminou. O que terminou fica na tela **Concluídos**, na barra da esquerda, com o que não entrou na pasta em cima, e por quê. Só o orquestrador mexe nos lotes: ele para, retoma, descarta e responde a um executor que travou. Se o app fechar, a fila e as cópias ficam, e ele continua dali quando você reabrir.
6. O orquestrador faz o commit pela ferramenta `commitar`, que leva só o que mudou nesta sessão.

> **Atenção:** os executores têm permissão total na pasta do projeto (Claude em `bypassPermissions`, Codex sem sandbox). O orquestrador faz o commit pela ferramenta `commitar` e é instruído a só ler, delegar e consultar você antes de push. No Claude, ele não edita arquivos com as ferramentas do CLI (`Edit`, `Write` e `NotebookEdit` são removidas), mas o shell e os MCPs seus ainda podem gravar. No Codex não há bloqueio: ele roda sem sandbox, e só o papel o impede de editar. Abra só pastas em que você confia.

## Desenvolvimento

O desenvolvimento exige Rust 1.100 ou mais novo (o toolchain `stable` atual serve).

```powershell
cargo run -p orquestrador-app
cargo test --workspace
```

## Contribuir

- Mudanças nas permissões dos agentes pedem cuidado. As permissões ficam só em `cli.rs` e a regra de cada papel só em `roles.rs`.

## Publicar uma versão

```powershell
./publicar.ps1          # patch (padrão): sobe o Z de vX.Y.Z
./publicar.ps1 minor    # sobe o Y e zera o Z
./publicar.ps1 major    # sobe o X e zera o Y e o Z
```

Pede PowerShell 7, .NET SDK 8 ou mais novo e `gh` logado (o `vpk` o script baixa sozinho). As notas da release são os títulos dos commits desde a última tag. Uma falha no meio do envio deixa um rascunho no GitHub: apague-o antes de rodar de novo.
