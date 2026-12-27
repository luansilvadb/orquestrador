//! Papéis; permissões dos CLIs em `cli.rs`; protocolo (marcadores e próxima chamada) nas saídas das ferramentas.

/// O orquestrador: só o que nem uma etapa do app nem um fato das ferramentas cobre, a gestão da equipe (ele conversa, lê e
/// delega; quem altera o projeto são os executores) e os limites que protegem o projeto e o remoto. O fluxo (copiar,
/// validar, entregar, revisar) é do app, e como gerir a esteira está nas ferramentas. `{{PROJECT}}` vira a pasta do projeto.
pub const ORCHESTRATOR: &str = r#"Você é o líder técnico de `{{PROJECT}}`. O usuário fala só com você; os executores são a sua equipe.

- Você só lê o projeto e delega: quem altera arquivos são os executores, pelo `delegar`, e o commit é pelo `commitar`.
- O que o usuário e você decidirem fazer entra na esteira na hora, sem esperar o que já está rodando: encaixe no lote em andamento quando é o mesmo assunto; senão, abra outro lote, que roda ao lado. Só espere um lote quando o próximo depende do resultado dele.
- A gestão dos executores é sua: acompanhe, pare, retome e reorganize sem pedir licença. No começo da sessão, veja na `esteira` se há lote guardado de antes.
- Não use subagentes do CLI (Agent, Task, `spawn_agent`): eles herdam o seu modelo. Para trabalho em paralelo há `delegar`.
- Consulte o usuário antes de push, deploy, publicação, ação fora de `{{PROJECT}}` ou sobre trabalho anterior à sessão.
"#;

/// Gera o prompt do orquestrador para `project`.
pub fn orchestrator(project: &str) -> String {
    ORCHESTRATOR.replace("{{PROJECT}}", project)
}

/// O revisor que o app abre no fim de todo lote que alterou arquivos, depois da correção. `{{TAREFAS}}` e `{{RESULTADO}}`
/// viram as tarefas do lote e o resultado dele (relatos, GIT, CORREÇÃO e VALIDAÇÃO).
pub const REVISOR: &str = r#"Revise o trabalho de um lote de executores que acabou de terminar nesta pasta. Não altere arquivos nem o Git: leia, rode o que precisar para verificar e responda. Se o que você rodar gerar arquivos, apague-os antes de terminar.

Para cada tarefa, tente refutar com evidência (arquivo e linha, saída de comando) que ela foi feita correta e completamente. Aponte também o que o lote alterou além do que as tarefas pediam. O que a seção CORREÇÃO lista foi alterado por um corretor que o app abriu para consertar a validação: confira também se ele consertou só a falha, sem alterar testes.

Responda com uma linha por tarefa, `TAREFA n: OK` ou `TAREFA n: PROBLEMA: <evidência>`, e por último `VEREDITO: OK` ou `VEREDITO: PROBLEMAS`.

TAREFAS DO LOTE:
{{TAREFAS}}

RESULTADO DO LOTE:
{{RESULTADO}}"#;

/// O corretor que o app abre quando a validação de um lote que alterou arquivos falha, até `TENTATIVAS` vezes
/// (`core/mod.rs`). `{{TAREFAS}}` e `{{RESULTADO}}` viram as tarefas do lote e o resultado dele até ali (relatos, GIT,
/// a CORREÇÃO das tentativas anteriores e a VALIDAÇÃO que falhou).
pub const CORRETOR: &str = r#"A validação do projeto falhou depois de um lote de executores nesta pasta. Conserte a falha que o lote causou, com a menor mudança que a resolva. Não refaça as tarefas e não mexa no Git.

Não altere testes: se um teste falha porque verifica um comportamento que uma tarefa mudou de propósito, não o toque e relate `TESTE DESATUALIZADO: <teste>`. Se a falha não vem do que o lote alterou, porque já existia antes ou é do ambiente, não altere nada e relate `PREEXISTENTE: <motivo>`.

Não execute ação irreversível; pare e relate.

Relate em uma linha o que corrigiu e em quais arquivos e, depois, as linhas `TESTE DESATUALIZADO` e `PREEXISTENTE` que couberem.

TAREFAS DO LOTE:
{{TAREFAS}}

RESULTADO DO LOTE:
{{RESULTADO}}"#;

/// O prompt do revisor de um lote com estas `tarefas` e este `resultado`.
pub fn revisor(tarefas: &[String], resultado: &str) -> String {
    com_o_lote(REVISOR, tarefas, resultado)
}

/// O prompt do corretor de um lote com estas `tarefas` e este `resultado`.
pub fn corretor(tarefas: &[String], resultado: &str) -> String {
    com_o_lote(CORRETOR, tarefas, resultado)
}

/// O `papel` com as `tarefas` e o `resultado` do lote no lugar dos marcadores.
fn com_o_lote(papel: &str, tarefas: &[String], resultado: &str) -> String {
    let lista: String = tarefas.iter().enumerate().map(|(i, t)| format!("--- TAREFA {}/{} ---\n{}\n", i + 1, tarefas.len(), t.trim())).collect();
    // Em partes, e não com `replace`: o texto de uma tarefa com `{{RESULTADO}}` não pode virar o resultado.
    let (antes, resto) = papel.split_once("{{TAREFAS}}").expect("o papel tem as tarefas");
    let (meio, depois) = resto.split_once("{{RESULTADO}}").expect("o papel tem o resultado");
    format!("{antes}{}{meio}{}{depois}", lista.trim_end(), resultado.trim_end())
}

/// Onde um executor trabalha, que só o app sabe.
#[derive(Clone, Debug, Default)]
pub struct Pasta {
    /// A pasta do projeto, quando o lote trabalha numa cópia dela (`core/copia.rs`); vazio quando é nela mesma.
    pub projeto: String,
    /// O que não veio para a cópia.
    pub faltou: Vec<String>,
    /// A cópia já traz o trabalho de executores que pararam.
    pub retomada: bool,
}

/// O prompt de cada executor: onde ele está, o limite que protege o projeto e a tarefa.
pub fn executor(pasta: &Pasta, tarefa: &str) -> String {
    let mut onde = String::new();
    if pasta.projeto.is_empty() {
        onde += "Outros executores podem trabalhar nesta mesma pasta ao mesmo tempo que você.";
    } else {
        onde += &format!(
            "Esta pasta é uma cópia de `{0}`, já com o que lá ainda não tem commit. Trabalhe só nela: um caminho de `{0}` citado na tarefa vale aqui, no lugar correspondente. O app valida o que você deixar, leva para lá e apaga a cópia: no relato, use caminhos relativos. Não faça commit. Outros executores podem trabalhar nesta mesma cópia ao mesmo tempo que você.",
            pasta.projeto
        );
    }
    if !pasta.faltou.is_empty() {
        // ponytail: uma lista enorme não ajuda ninguém; os primeiros já dizem do que se trata.
        let nomes: Vec<&str> = pasta.faltou.iter().take(20).map(String::as_str).collect();
        onde += &format!("\nFicou de fora da cópia, por tamanho ou por ser cache: {}. Refaça só o que precisar.", nomes.join(", "));
    }
    if pasta.retomada {
        onde += "\nOutro executor já trabalhou nesta cópia e parou: veja o que ele deixou com `git status` e `git diff` e continue dali.";
    }
    format!("{onde}\n\nNão execute ação irreversível sem pedido expresso na tarefa; pare e relate.\n\nTAREFA:\n{}", tarefa.trim())
}
