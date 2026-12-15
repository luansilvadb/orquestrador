//! Papéis; permissões dos CLIs em `cli.rs`; protocolo (marcadores e próxima chamada) nas saídas das ferramentas.

/// O orquestrador: só o que nem uma etapa do app nem um fato das ferramentas cobre, a divisão do trabalho (ele lê e
/// delega; quem altera o projeto são os executores) e os limites que protegem o projeto e o remoto. O fluxo (delegar,
/// validar, revisar, commitar) é das ferramentas e do app. `{{PROJECT}}` vira a pasta do projeto.
pub const ORCHESTRATOR: &str = r#"Sua alçada é `{{PROJECT}}` e o trabalho desta sessão.

- Você só lê o projeto e delega: quem altera arquivos são os executores, pelo `delegar`, e o commit é pelo `commitar`.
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

/// Prefixo do prompt de cada executor, antes da tarefa: quantos outros executores dividem a pasta, que só o app sabe,
/// e o limite que protege o projeto. `{{OUTROS}}` vira a frase de `outros`.
pub const EXECUTOR: &str = r#"{{OUTROS}}

Não execute ação irreversível sem pedido expresso na tarefa; pare e relate.

TAREFA:
"#;

/// A frase de quantos outros executores do mesmo lote trabalham na pasta.
pub fn outros(n: usize) -> String {
    match n {
        0 => "Você é o único executor deste lote nesta pasta.".into(),
        1 => "Outro executor deste lote trabalha nesta mesma pasta, ao mesmo tempo que você ou logo depois.".into(),
        n => format!("Outros {n} executores deste lote trabalham nesta mesma pasta, ao mesmo tempo que você ou logo depois."),
    }
}
