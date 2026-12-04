//! O lote do orquestrador: publica as tarefas na pasta da sessão e espera o resultado que o app grava. Quem chama
//! é o servidor MCP (`mcp.rs`): `delegar` publica e espera, e `aguardar` volta a esperar o lote mais recente ainda
//! não entregue.
//! O app lê `requests\` e grava `results\<lote>.txt`; este módulo nunca escreve o resultado. A marca
//! `results\<lote>.delivered` é gravada por quem chama, só depois que a resposta saiu: sem ela, `aguardar`
//! pega o lote de novo.
use crate::agents::hook;
use crate::agents::session::owner_gone;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Quanto uma chamada espera o lote antes de devolver `--- EM ANDAMENTO ---`.
pub const WINDOW: Duration = Duration::from_secs(840);
const POLL: Duration = Duration::from_millis(250);
const NOT_ACTIVE: &str = "A pasta não é uma sessão ativa do orquestrador.";
const DEAD: &str = "A sessão do orquestrador terminou antes do fim do lote.";

/// O que a espera devolve: o resultado do lote, com a marca que só deve ser gravada depois da entrega, ou o prazo
/// sem resultado.
#[derive(Debug)]
pub enum Waited {
    Result { text: String, marker: PathBuf },
    Running,
}

/// A pasta é uma sessão ativa: o app a criou e declara o dono em `owner`. Sem isso, nenhuma ferramenta age.
pub fn check_session(session: &Path) -> Result<(), String> {
    if session.join("owner").is_file() {
        Ok(())
    } else {
        Err(NOT_ACTIVE.into())
    }
}

/// O manifesto de um lote: as tarefas, na ordem, num arquivo só. O app lê este arquivo de uma vez, então um lote
/// não pode ser aceito pela metade.
pub const MANIFEST: &str = "tarefas.json";
pub(super) const MAX_TASKS_PER_BATCH: usize = 1_000;

/// As tarefas de um lote: até `MAX_TASKS_PER_BATCH`, pelo menos uma e nenhuma em branco. `empty` e `blank` são as
/// mensagens dos dois últimos casos, que mudam conforme o lado (quem publica ou quem lê o manifesto).
fn check_tasks(tasks: &[String], empty: &str, blank: &str) -> Result<(), String> {
    let count = tasks.len();
    if count > MAX_TASKS_PER_BATCH {
        return Err(format!("O lote tem {count} tarefas. O máximo por lote é {MAX_TASKS_PER_BATCH}."));
    }
    if tasks.is_empty() {
        return Err(empty.into());
    }
    if tasks.iter().any(|task| task.trim().is_empty()) {
        return Err(blank.into());
    }
    Ok(())
}

/// Publica as tarefas como um lote novo, na ordem em que vieram, exatamente como vieram. O manifesto é o único
/// arquivo do lote e vai junto com a pasta, publicada por renomeação.
pub fn publish(session: &Path, tasks: &[String]) -> Result<String, String> {
    check_tasks(tasks, "Nenhuma tarefa: `tarefas` precisa ter pelo menos um texto.", "Tarefa vazia.")?;
    let id = hook::unique();
    let requests = session.join("requests");
    let tmp = requests.join(format!("{id}.tmp"));
    let io = |e: std::io::Error| format!("Não foi possível publicar o lote em {}: {e}", requests.display());
    let manifest = serde_json::to_vec(tasks).map_err(|e| format!("Não foi possível publicar o lote: {e}"))?;
    std::fs::create_dir(&tmp).map_err(io)?;
    let published = std::fs::write(tmp.join(MANIFEST), manifest).and_then(|()| hook::rename_retrying(&tmp, &requests.join(&id)));
    if let Err(e) = published {
        // O lote não saiu: a pasta temporária não fica para trás.
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(io(e));
    }
    Ok(id)
}

/// Lê e valida o manifesto de um lote publicado. Quem chama recusa o lote inteiro se houver erro.
pub fn read_manifest(batch: &Path) -> Result<Vec<String>, String> {
    let file = batch.join(MANIFEST);
    let bytes = std::fs::read(&file).map_err(|e| format!("não foi possível abrir {}: {e}", file.display()))?;
    let tasks: Vec<String> =
        serde_json::from_slice(&bytes).map_err(|e| format!("o manifesto não é uma lista de textos: {e}"))?;
    check_tasks(&tasks, "o lote chegou sem tarefas", "o lote tem tarefa vazia")?;
    Ok(tasks)
}

/// O lote que `aguardar` espera, entre os que ainda não foram entregues: o mais recente já pronto, ou, sem nenhum
/// pronto, o mais recente. Um lote que não termina (não há prazo total) não esconde o resultado de outro.
pub fn resume(session: &Path) -> Result<String, String> {
    let results = session.join("results");
    let mut pending: Vec<String> = std::fs::read_dir(session.join("requests"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|id| !id.ends_with(".tmp") && !results.join(format!("{id}.delivered")).exists())
        .collect();
    pending.sort();
    let ready = pending.iter().rposition(|id| results.join(format!("{id}.txt")).is_file());
    let pick = ready.or(pending.len().checked_sub(1));
    pick.map(|i| pending.swap_remove(i)).ok_or_else(|| "Nenhum lote aguardando entrega.".to_string())
}

/// Espera o resultado do lote por até `window`. A espera acaba com o resultado, que segue inteiro ao orquestrador,
/// ou com o prazo. Se a sessão morrer antes, falha em vez de esperar para sempre.
pub fn wait(session: &Path, id: &str, window: Duration) -> Result<Waited, String> {
    let result = session.join("results").join(format!("{id}.txt"));
    let started = Instant::now();
    loop {
        if result.is_file() {
            let text = std::fs::read_to_string(&result).map_err(|e| format!("Não foi possível ler {}: {e}", result.display()))?;
            let marker = session.join("results").join(format!("{id}.delivered"));
            return Ok(Waited::Result { text, marker });
        }
        if owner_gone(session) {
            return Err(DEAD.into());
        }
        if started.elapsed() >= window {
            return Ok(Waited::Running);
        }
        std::thread::sleep(POLL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{session, write};

    #[test]
    fn lote_sai_inteiro_e_renomeado_com_o_texto_exato() {
        let dir = &session("orq-delegar", "publica", true).0;
        let tasks = ["Tarefa A\nlinha 2 d'água", "Diga \"oi\" e \\\"tchau\\\" e a barra \\", "{\"a\":\"b\\\"c\"}"];
        let id = publish(dir, &tasks.map(String::from)).unwrap();
        let batch = dir.join("requests").join(&id);
        let manifest: Vec<String> = serde_json::from_slice(&std::fs::read(batch.join(MANIFEST)).unwrap()).unwrap();
        assert_eq!(manifest, tasks, "o texto exato, na ordem, no manifesto");
        assert_eq!(read_manifest(&batch).unwrap(), tasks, "o leitor devolve o que o escritor gravou");
        let names: Vec<String> = std::fs::read_dir(&batch).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(names, [MANIFEST], "o manifesto é o único arquivo do lote");
        let names: Vec<String> = std::fs::read_dir(dir.join("requests")).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(names, [id]);
    }

    #[test]
    fn manifesto_gravado_diretamente_respeita_o_teto() {
        let dir = &session("orq-delegar", "teto", true).0;
        let batch = dir.join("requests").join("direto");
        let mut tasks: Vec<_> = (1..=MAX_TASKS_PER_BATCH).map(|n| format!("Tarefa {n}")).collect();
        write(&batch, MANIFEST, serde_json::to_vec(&tasks).unwrap());
        assert_eq!(read_manifest(&batch).unwrap(), tasks);

        tasks.push("Tarefa extra".into());
        write(&batch, MANIFEST, serde_json::to_vec(&tasks).unwrap());
        assert_eq!(read_manifest(&batch).unwrap_err(), "O lote tem 1001 tarefas. O máximo por lote é 1000.");
    }

    #[test]
    fn tarefa_invalida_nao_publica_nada() {
        let dir = &session("orq-delegar", "invalida", true).0;
        assert!(publish(dir, &[]).unwrap_err().contains("Nenhuma tarefa"));
        assert!(publish(dir, &["ok".into(), "  \n".into()]).unwrap_err().contains("Tarefa vazia"));
        assert_eq!(std::fs::read_dir(dir.join("requests")).unwrap().count(), 0);
    }

    #[test]
    fn aguardar_pega_o_lote_mais_recente_que_nao_foi_entregue() {
        let dir = &session("orq-delegar", "retoma", true).0;
        for id in ["00000000000000000001-aaaaaaaa", "00000000000000000002-bbbbbbbb", "00000000000000000003-cccccccc", "00000000000000000004-dddddddd.tmp"] {
            std::fs::create_dir_all(dir.join("requests").join(id)).unwrap();
        }
        std::fs::write(dir.join("results").join("00000000000000000003-cccccccc.delivered"), "").unwrap();
        assert_eq!(resume(dir).unwrap(), "00000000000000000002-bbbbbbbb");
        for id in ["00000000000000000001-aaaaaaaa", "00000000000000000002-bbbbbbbb"] {
            std::fs::write(dir.join("results").join(format!("{id}.delivered")), "").unwrap();
        }
        assert_eq!(resume(dir).unwrap_err(), "Nenhum lote aguardando entrega.");
    }

    #[test]
    fn aguardar_prefere_um_lote_ja_pronto_a_um_mais_recente_ainda_rodando() {
        let dir = &session("orq-delegar", "pronto", true).0;
        let (a, b, c) = ("00000000000000000001-aaaaaaaa", "00000000000000000002-bbbbbbbb", "00000000000000000003-cccccccc");
        for id in [a, b, c] {
            std::fs::create_dir_all(dir.join("requests").join(id)).unwrap();
        }
        // A e B prontos, C ainda rodando: sai o mais recente dos prontos, e C não esconde nenhum deles.
        for id in [a, b] {
            std::fs::write(dir.join("results").join(format!("{id}.txt")), "--- FIM ---\n").unwrap();
        }
        assert_eq!(resume(dir).unwrap(), b);
        std::fs::write(dir.join("results").join(format!("{b}.delivered")), "").unwrap();
        assert_eq!(resume(dir).unwrap(), a);
        std::fs::write(dir.join("results").join(format!("{a}.delivered")), "").unwrap();
        // Sem nenhum pronto, volta a esperar o mais recente.
        assert_eq!(resume(dir).unwrap(), c);
    }

    #[test]
    fn espera_devolve_o_resultado_inteiro_e_a_marca() {
        let dir = &session("orq-delegar", "espera", true).0;
        std::fs::write(dir.join("results").join("x.txt"), "--- EXECUTOR 1/1 ---\nok\n").unwrap();
        let Waited::Result { text, marker } = wait(dir, "x", WINDOW).unwrap() else { panic!("o resultado devia sair") };
        assert_eq!(text, "--- EXECUTOR 1/1 ---\nok\n");
        assert!(marker.ends_with("x.delivered"));
    }

    #[test]
    fn sessao_morta_com_lote_pendente_falha_em_vez_de_esperar() {
        let dir = &session("orq-delegar", "morta", false).0;
        assert_eq!(wait(dir, "nunca", WINDOW).unwrap_err(), DEAD);
    }

    #[test]
    fn sessao_apagada_no_meio_da_espera_falha_em_vez_de_esperar() {
        let dir = &session("orq-delegar", "apagada", true).0;
        std::fs::remove_file(dir.join("owner")).unwrap();
        assert_eq!(wait(dir, "nunca", WINDOW).unwrap_err(), DEAD);
    }

    #[test]
    fn pasta_sem_dono_nao_e_sessao_ativa() {
        let dir = &session("orq-delegar", "ativa", true).0;
        assert!(check_session(dir).is_ok());
        let nowhere = std::env::temp_dir().join(format!("orq-delegar-{}-inexistente", std::process::id()));
        assert_eq!(check_session(&nowhere).unwrap_err(), NOT_ACTIVE);
    }

    #[test]
    fn nome_do_lote_ordena_pelo_tempo() {
        let first = hook::unique();
        std::thread::sleep(Duration::from_millis(2));
        let second = hook::unique();
        assert!(first < second, "{first} < {second}");
        assert_eq!(first.as_bytes()[32], b'-');
    }
}
