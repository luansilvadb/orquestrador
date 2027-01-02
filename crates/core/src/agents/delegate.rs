//! O lote do lado do servidor MCP (`mcp.rs`): publica `requests\<lote>.json` e espera `results\<lote>.txt`, que só o app
//! grava. Cada arquivo tem um único escritor, e quem lê nunca o renomeia nem apaga.
use crate::agents::hook;
use crate::agents::roles::Tipo;
use crate::agents::session::{owner_gone, owner_of, Declared};
use crate::publicar::publicar;
use std::collections::hash_map::{Entry, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};
use serde::{Deserialize, Serialize};

/// Quanto uma chamada espera o lote antes de devolver `--- EM ANDAMENTO ---`, quando o CLI não diz a janela dele (`cli.rs`).
pub const WINDOW: Duration = Duration::from_secs(840);
const POLL: Duration = Duration::from_millis(250);
const NOT_ACTIVE: &str = "A pasta não é uma sessão ativa do Coordenador.";
const DEAD: &str = "A sessão do Coordenador terminou antes do fim do lote.";
const NONE_PENDING: &str = "Nenhum lote aguardando entrega.";

/// O que a espera devolve: o resultado do lote `id`, já reservado; o prazo sem resultado; ou os lotes esperados já
/// entregues por outra chamada.
#[derive(Debug)]
pub enum Waited {
    Result { id: String, text: String },
    Running,
    Taken,
    /// A resposta de uma ferramenta que não entrega lote (`pedido.rs`).
    Texto(String),
}

/// As reservas das chamadas deste processo, por lote: `false` até a resposta sair, `true` depois. A marca em disco só
/// é gravada depois da resposta e pode falhar; a reserva é o que impede duas chamadas simultâneas de entregarem o mesmo
/// lote, e o que o mantém entregue neste processo mesmo sem a marca.
#[derive(Default)]
pub struct Claims(Mutex<HashMap<String, bool>>);

impl Claims {
    fn map(&self) -> MutexGuard<'_, HashMap<String, bool>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Reserva `id`; falso se outra chamada já o tem.
    fn claim(&self, id: &str) -> bool {
        let mut map = self.map();
        let Entry::Vacant(free) = map.entry(id.to_string()) else { return false };
        free.insert(false);
        true
    }

    /// Solta a reserva de um lote que não foi entregue: a próxima espera o pega.
    pub fn release(&self, id: &str) {
        self.map().remove(id);
    }

    /// O lote `id` saiu na resposta: fica entregue neste processo e ganha a marca, que um servidor reaberto lê.
    pub fn deliver(&self, session: &Path, id: &str) {
        self.map().insert(id.to_string(), true);
        let marker = marker(session, id);
        if let Err(e) = publicar(&marker, b"") {
            // O stderr vai para o log do CLI.
            eprintln!("Aviso: a marca de entregue {} não foi gravada: {e}", marker.display());
        }
    }

    fn delivered(&self, session: &Path, id: &str) -> bool {
        let here = self.map().get(id) == Some(&true);
        here || marker(session, id).exists()
    }
}

/// A pasta é uma sessão ativa: o app a criou e declara o dono em `owner`. Sem isso, nenhuma ferramenta age.
pub fn check_session(session: &Path) -> Result<(), String> {
    match owner_of(session) {
        Declared::Missing => Err(NOT_ACTIVE.into()),
        _ => Ok(()),
    }
}

/// A pasta dos lotes publicados na sessão.
pub(crate) fn pasta_requests(session: &Path) -> PathBuf {
    session.join("requests")
}

/// A pasta dos resultados e das marcas de entregue, que só o app e o servidor gravam.
pub(crate) fn pasta_results(session: &Path) -> PathBuf {
    session.join("results")
}

/// O lote `id`: um arquivo só, com as tarefas na ordem, que o app lê de uma vez.
pub fn request_file(session: &Path, id: &str) -> PathBuf {
    pasta_requests(session).join(format!("{id}.json"))
}

/// O resultado do lote `id`, que só o app grava.
pub fn result_file(session: &Path, id: &str) -> PathBuf {
    pasta_results(session).join(format!("{id}.txt"))
}

/// O `<id>` de cada `<id>.json` de `pasta`, em ordem (o nome é cronológico). O temporário de uma publicação não termina
/// em `.json`.
pub(crate) fn ids_json(pasta: &Path) -> Vec<String> {
    let mut ids: Vec<String> = std::fs::read_dir(pasta)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_string_lossy().strip_suffix(".json").filter(|id| !id.is_empty()).map(String::from))
        .collect();
    ids.sort();
    ids
}

/// Os lotes publicados na sessão, em ordem.
pub fn requests(session: &Path) -> Vec<String> {
    ids_json(&pasta_requests(session))
}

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

/// O que o arquivo de um lote traz.
#[derive(Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Manifesto {
    /// O assunto do lote em poucas palavras, como a tela o mostra.
    pub titulo: Option<String>,
    pub tarefas: Vec<String>,
    /// O lote em que elas entram, ou cuja cópia continuam. Só com ele as `tarefas` podem vir vazias: refaz as que faltaram.
    pub lote: Option<String>,
    /// Leva o que está na cópia do `lote` para a pasta do projeto, mesmo com tarefa que não terminou.
    pub entregar: bool,
    /// O tipo dos agentes; sem ele, o do lote que se continua ou o implementador.
    pub tipo: Option<Tipo>,
    /// Em vez de um lote, o commit do que é desta sessão. O resultado dele volta do mesmo jeito.
    pub commit: Option<Commit>,
}

/// O commit das mudanças desta sessão. O que entra é o app que decide, pela foto da abertura (`core/commit.rs`).
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Commit {
    pub mensagem: String,
    /// Direto, sem a suíte e sem o revisor: só quando o usuário pede.
    pub sem_revisao: bool,
}

impl Manifesto {
    /// Um lote novo com estas tarefas.
    pub fn novo(tarefas: &[String]) -> Manifesto {
        Manifesto { tarefas: tarefas.to_vec(), ..Manifesto::default() }
    }

    /// Não traz tarefa, e está certo assim: refaz o que faltou num lote ou é um commit.
    fn sem_tarefas(&self) -> bool {
        self.tarefas.is_empty() && (self.lote.is_some() || self.commit.is_some())
    }
}

/// Publica o lote, com as tarefas na ordem em que vieram, exatamente como vieram, num arquivo só.
pub fn publish(session: &Path, manifesto: &Manifesto) -> Result<String, String> {
    if !manifesto.sem_tarefas() {
        check_tasks(&manifesto.tarefas, "Nenhuma tarefa: `tarefas` precisa ter pelo menos um texto.", "Tarefa vazia.")?;
    }
    let id = hook::unique();
    let file = request_file(session, &id);
    let manifest = serde_json::to_vec(manifesto).map_err(|e| format!("Não foi possível publicar o lote: {e}"))?;
    publicar(&file, &manifest).map_err(|e| format!("Não foi possível publicar o lote em {}: {e}", file.display()))?;
    Ok(id)
}

/// Lê e valida o arquivo de um lote publicado. Quem chama recusa o lote inteiro se houver erro.
pub fn read_manifest(file: &Path) -> Result<Manifesto, String> {
    let bytes = std::fs::read(file).map_err(|e| format!("não foi possível abrir {}: {e}", file.display()))?;
    let manifesto: Manifesto = serde_json::from_slice(&bytes).map_err(|e| format!("o manifesto está fora do formato: {e}"))?;
    if !manifesto.sem_tarefas() {
        check_tasks(&manifesto.tarefas, "o lote chegou sem tarefas", "o lote tem tarefa vazia")?;
    }
    Ok(manifesto)
}

/// A marca de entregue do lote `id`, gravada depois que a resposta sai.
pub fn marker(session: &Path, id: &str) -> PathBuf {
    pasta_results(session).join(format!("{id}.delivered"))
}

/// O id do aviso `n` do lote `id`: algo que o Coordenador precisa saber antes do fim dele. Tem arquivo de resultado e marca de
/// entregue como um lote, e quem espera o lote o recebe.
pub fn aviso(id: &str, n: u64) -> String {
    format!("{id}.aviso{n}")
}

/// Os avisos já gravados dos lotes `ids`.
fn avisos(session: &Path, ids: &[&String]) -> Vec<String> {
    let mut avisos: Vec<String> = std::fs::read_dir(pasta_results(session))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_string_lossy().strip_suffix(".txt").map(String::from))
        .filter(|nome| nome.split_once(".aviso").is_some_and(|(lote, _)| ids.iter().any(|id| *id == lote)))
        .collect();
    avisos.sort();
    avisos
}

/// Os resultados e avisos que ninguém recebeu, gravados há mais de `idade`: nenhuma chamada os espera.
pub fn esquecidos(session: &Path, idade: Duration) -> Vec<String> {
    let abertos: Vec<String> = requests(session).into_iter().filter(|id| !marker(session, id).exists()).collect();
    let avisos = avisos(session, &abertos.iter().collect::<Vec<_>>());
    let velho = |id: &String| {
        std::fs::metadata(result_file(session, id)).and_then(|m| m.modified()).is_ok_and(|em| em.elapsed().unwrap_or_default() >= idade)
    };
    abertos.into_iter().chain(avisos.into_iter().filter(|id| !marker(session, id).exists())).filter(velho).collect()
}

/// Os lotes que `aguardar` espera: os publicados que ainda não foram entregues, do mais antigo ao mais novo.
pub fn pending(session: &Path, claims: &Claims) -> Result<Vec<String>, String> {
    let ids: Vec<String> = requests(session).into_iter().filter(|id| !claims.delivered(session, id)).collect();
    if ids.is_empty() {
        return Err(NONE_PENDING.into());
    }
    Ok(ids)
}

/// Espera por até `window` (ou até `stop`) o resultado de um dos lotes `ids`, ou um aviso deles, e o devolve inteiro: o mais
/// antigo já pronto, ou o primeiro que ficar pronto, sem que um lote que não termina esconda outro. O lote é reservado no mesmo
/// passo em que é visto pronto; quem recebe `Result` e não responde o solta. Lote reservado por outra chamada é
/// pulado, e o que ela entregou sai do conjunto. A sessão que morre encerra a espera com erro.
pub fn wait(session: &Path, ids: &[String], window: Duration, stop: &dyn Fn() -> bool, claims: &Claims) -> Result<Waited, String> {
    let result = |id: &str| result_file(session, id);
    let pronto = esperar(session, window, stop, DEAD, || {
        let left: Vec<&String> = ids.iter().filter(|id| !claims.delivered(session, id)).collect();
        if left.is_empty() {
            return Some(Ok(Waited::Taken));
        }
        let avisos = avisos(session, &left).into_iter().filter(|id| !claims.delivered(session, id));
        let id = left.iter().map(|id| id.to_string()).chain(avisos).find(|id| result(id).is_file() && claims.claim(id))?;
        Some(match std::fs::read_to_string(result(&id)) {
            Ok(text) => Ok(Waited::Result { id, text }),
            Err(e) => {
                claims.release(&id);
                Err(format!("Não foi possível ler {}: {e}", result(&id).display()))
            }
        })
    })?;
    Ok(pronto.unwrap_or(Waited::Running))
}

/// A espera das ferramentas do servidor: a cada `POLL`, `pronto` dá a resposta ou `None`; sem ela, a sessão morta
/// encerra com `Err(morta)` e o fim de `window` (ou `stop`) devolve `Ok(None)`.
pub(super) fn esperar<T>(
    session: &Path,
    window: Duration,
    stop: &dyn Fn() -> bool,
    morta: &str,
    mut pronto: impl FnMut() -> Option<Result<T, String>>,
) -> Result<Option<T>, String> {
    let started = Instant::now();
    loop {
        if let Some(feito) = pronto() {
            return feito.map(Some);
        }
        if owner_gone(session) {
            return Err(morta.into());
        }
        if started.elapsed() >= window || stop() {
            return Ok(None);
        }
        std::thread::sleep(POLL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{names, session};

    const NEVER: &dyn Fn() -> bool = &|| false;

    fn ids(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn lote_sai_inteiro_num_arquivo_com_o_texto_exato() {
        let dir = &session("orq-delegar", "publica", true).0;
        let tasks = ["Tarefa A\nlinha 2 d'água", "Diga \"oi\" e \\\"tchau\\\" e a barra \\", "{\"a\":\"b\\\"c\"}"];
        let id = publish(dir, &Manifesto::novo(&tasks.map(String::from))).unwrap();
        let file = request_file(dir, &id);
        let manifest: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(manifest["tarefas"], serde_json::json!(tasks), "o texto exato, na ordem, no arquivo do lote");
        assert_eq!(read_manifest(&file).unwrap().tarefas, tasks, "o leitor devolve o que o escritor gravou");
        assert_eq!(names(&dir.join("requests")), [format!("{id}.json")], "o lote é um arquivo só, sem temporário");
        assert_eq!(requests(dir), [id]);
    }

    #[test]
    fn manifesto_gravado_diretamente_respeita_o_teto() {
        let dir = &session("orq-delegar", "teto", true).0;
        let file = request_file(dir, "direto");
        let mut tasks: Vec<_> = (1..=MAX_TASKS_PER_BATCH).map(|n| format!("Tarefa {n}")).collect();
        std::fs::write(&file, serde_json::to_vec(&Manifesto::novo(&tasks)).unwrap()).unwrap();
        assert_eq!(read_manifest(&file).unwrap().tarefas, tasks);

        tasks.push("Tarefa extra".into());
        std::fs::write(&file, serde_json::to_vec(&Manifesto::novo(&tasks)).unwrap()).unwrap();
        assert_eq!(read_manifest(&file).unwrap_err(), "O lote tem 1001 tarefas. O máximo por lote é 1000.");
    }

    #[test]
    fn tarefa_invalida_nao_publica_nada() {
        let dir = &session("orq-delegar", "invalida", true).0;
        assert!(publish(dir, &Manifesto::novo(&[])).unwrap_err().contains("Nenhuma tarefa"));
        assert!(publish(dir, &Manifesto::novo(&["ok".into(), "  \n".into()])).unwrap_err().contains("Tarefa vazia"));
        assert_eq!(std::fs::read_dir(dir.join("requests")).unwrap().count(), 0);
    }

    #[test]
    fn pendentes_sao_os_lotes_publicados_nao_entregues_em_ordem() {
        let dir = &session("orq-delegar", "pendentes", true).0;
        for name in ["00000000000000000003-cccccccc.json", "00000000000000000001-aaaaaaaa.json", "00000000000000000002-bbbbbbbb.json", "00000000000000000004-dddddddd.json.1-0.tmp"] {
            std::fs::write(dir.join("requests").join(name), "[\"x\"]").unwrap();
        }
        std::fs::write(marker(dir, "00000000000000000003-cccccccc"), "").unwrap();
        let claims = Claims::default();
        assert_eq!(pending(dir, &claims).unwrap(), ["00000000000000000001-aaaaaaaa", "00000000000000000002-bbbbbbbb"]);
        for id in ["00000000000000000001-aaaaaaaa", "00000000000000000002-bbbbbbbb"] {
            std::fs::write(marker(dir, id), "").unwrap();
        }
        assert_eq!(pending(dir, &claims).unwrap_err(), NONE_PENDING);
    }

    /// A e B prontos, C ainda rodando: sai o mais antigo dos prontos, e C não esconde nenhum deles.
    #[test]
    fn aguardar_entrega_o_mais_antigo_ja_pronto() {
        let dir = &session("orq-delegar", "pronto", true).0;
        let (a, b, c) = ("00000000000000000001-aaaaaaaa", "00000000000000000002-bbbbbbbb", "00000000000000000003-cccccccc");
        for id in [a, b, c] {
            std::fs::write(request_file(dir, id), "[\"x\"]").unwrap();
        }
        for id in [a, b] {
            std::fs::write(result_file(dir, id), format!("{id}\n--- FIM ---\n")).unwrap();
        }
        let claims = Claims::default();
        let next = || match wait(dir, &pending(dir, &claims).unwrap(), Duration::from_millis(300), NEVER, &claims).unwrap() {
            Waited::Result { id, text } => {
                claims.deliver(dir, &id);
                text
            }
            other => format!("{other:?}"),
        };
        assert!(next().starts_with(a));
        assert!(next().starts_with(b));
        assert_eq!(next(), "Running", "sem nenhum pronto, a espera acaba no prazo");
    }

    /// Dois pendentes, nenhum pronto: o mais antigo termina durante a espera e sai na hora, sem esperar o mais novo.
    #[test]
    fn o_mais_antigo_que_termina_durante_a_espera_sai_sem_esperar_o_mais_novo() {
        let dir = &session("orq-delegar", "durante", true).0;
        let (a, b) = ("00000000000000000001-aaaaaaaa", "00000000000000000002-bbbbbbbb");
        for id in [a, b] {
            std::fs::write(request_file(dir, id), "[\"x\"]").unwrap();
        }
        let result = result_file(dir, a);
        let writer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(400));
            std::fs::write(result, "A pronto\n--- FIM ---\n").unwrap();
        });
        let started = Instant::now();
        let claims = Claims::default();
        let Waited::Result { id, text } = wait(dir, &pending(dir, &claims).unwrap(), Duration::from_secs(30), NEVER, &claims).unwrap() else { panic!("A devia sair") };
        writer.join().unwrap();
        assert_eq!((id.as_str(), text.as_str()), (a, "A pronto\n--- FIM ---\n"));
        assert!(started.elapsed() < Duration::from_secs(5), "esperou {:?}", started.elapsed());
    }

    /// Lote que outra chamada entregou enquanto esta esperava sai do conjunto: não é entregue duas vezes.
    #[test]
    fn lote_entregue_por_outra_chamada_sai_da_espera() {
        let dir = &session("orq-delegar", "outra", true).0;
        std::fs::write(marker(dir, "x"), "").unwrap();
        std::fs::write(result_file(dir, "x"), "--- FIM ---\n").unwrap();
        assert!(matches!(wait(dir, &ids(&["x"]), WINDOW, NEVER, &Claims::default()), Ok(Waited::Taken)));
    }

    /// Lote reservado por outra chamada (que ainda vai responder) é pulado: a espera pega o seguinte ou acaba no
    /// prazo. Solta a reserva, ele volta a sair.
    #[test]
    fn lote_reservado_por_outra_chamada_e_pulado_ate_ser_solto() {
        let dir = &session("orq-delegar", "reservado", true).0;
        for id in ["a", "b"] {
            std::fs::write(result_file(dir, id), format!("{id}\n--- FIM ---\n")).unwrap();
        }
        let claims = Claims::default();
        let got = |list: &[&str]| match wait(dir, &ids(list), Duration::from_millis(300), NEVER, &claims).unwrap() {
            Waited::Result { id, .. } => id,
            other => format!("{other:?}"),
        };
        assert_eq!(got(&["a", "b"]), "a");
        assert_eq!(got(&["a", "b"]), "b", "a está reservado: sai o seguinte");
        assert_eq!(got(&["a", "b"]), "Running", "os dois reservados: nada sai até o prazo");
        claims.release("a");
        assert_eq!(got(&["a"]), "a", "a reserva solta, o lote volta a sair");
    }

    #[test]
    fn espera_devolve_o_resultado_inteiro() {
        let dir = &session("orq-delegar", "espera", true).0;
        std::fs::write(result_file(dir, "x"), "--- AGENTE 1/1 ---\nok\n").unwrap();
        let Waited::Result { id, text } = wait(dir, &ids(&["x"]), WINDOW, NEVER, &Claims::default()).unwrap() else { panic!("o resultado devia sair") };
        assert_eq!((id.as_str(), text.as_str()), ("x", "--- AGENTE 1/1 ---\nok\n"));
    }

    /// A resposta saiu, mas a marca não pôde ser gravada: neste processo o lote segue entregue pela reserva, e
    /// `aguardar` não o espera de novo (nem passa 840 s para devolver EM ANDAMENTO de um lote já entregue).
    #[test]
    fn lote_entregue_sem_marca_nao_volta_a_ser_esperado() {
        let dir = &session("orq-delegar", "sem-marca", true).0;
        std::fs::write(request_file(dir, "x"), "[\"x\"]").unwrap();
        std::fs::write(result_file(dir, "x"), "--- FIM ---\n").unwrap();
        let claims = Claims::default();
        let Waited::Result { id, .. } = wait(dir, &pending(dir, &claims).unwrap(), WINDOW, NEVER, &claims).unwrap() else { panic!("o resultado devia sair") };
        // A marca vai para uma pasta que não existe: a gravação falha.
        claims.deliver(&dir.join("sumida"), &id);
        assert!(!marker(dir, "x").exists());
        assert_eq!(pending(dir, &claims).unwrap_err(), NONE_PENDING);
        let started = Instant::now();
        assert!(matches!(wait(dir, &ids(&["x"]), WINDOW, NEVER, &claims), Ok(Waited::Taken)));
        assert!(started.elapsed() < Duration::from_secs(5));
        assert_eq!(pending(dir, &Claims::default()).unwrap(), ["x"], "sem a reserva (outro processo), segue pendente");
    }

    #[test]
    fn quem_desiste_para_a_espera_sem_resultado() {
        let dir = &session("orq-delegar", "desiste", true).0;
        let started = Instant::now();
        assert!(matches!(wait(dir, &ids(&["nunca"]), WINDOW, &|| true, &Claims::default()), Ok(Waited::Running)));
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn sessao_morta_com_lote_pendente_falha_em_vez_de_esperar() {
        let dir = &session("orq-delegar", "morta", false).0;
        assert_eq!(wait(dir, &ids(&["nunca"]), WINDOW, NEVER, &Claims::default()).unwrap_err(), DEAD);
    }

    #[test]
    fn sessao_apagada_no_meio_da_espera_falha_em_vez_de_esperar() {
        let dir = &session("orq-delegar", "apagada", true).0;
        std::fs::remove_file(dir.join("owner")).unwrap();
        assert_eq!(wait(dir, &ids(&["nunca"]), WINDOW, NEVER, &Claims::default()).unwrap_err(), DEAD);
    }

    /// `owner` que existe mas não pôde ser lido não é a sessão sumida: a espera segue até o prazo.
    #[test]
    fn owner_ilegivel_nao_encerra_a_espera() {
        let dir = &session("orq-delegar", "ilegivel", true).0;
        std::fs::remove_file(dir.join("owner")).unwrap();
        std::fs::create_dir(dir.join("owner")).unwrap();
        assert!(check_session(dir).is_ok(), "a sessão segue ativa");
        assert!(matches!(wait(dir, &ids(&["nunca"]), Duration::from_millis(600), NEVER, &Claims::default()), Ok(Waited::Running)));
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
