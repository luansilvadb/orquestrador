//! Medição com os CLIs reais (chama modelo, por isso `#[ignore]`): o orquestrador delega um lote
//! de duas tarefas, o app o leva para a pasta do projeto, manda revisar e avisa o orquestrador, que busca o resultado. Uso, num repositório Git descartável
//! e novo a cada rodada (sem `e2e-a.txt`):
//!   $env:ORQ_REAL_REPO = 'C:\caminho\repo'; $env:ORQ_REAL = 'codex,claude'   # orquestrador,executor
//!   cargo test --test real -- --ignored --nocapture
use orquestrador_core::agents::cli::Exes;
use orquestrador_core::agents::delegate;
use orquestrador_core::agents::session::Places;
use orquestrador_core::config::Choice;
use orquestrador_core::core::{Core, Emit, ORCHESTRATOR};
use std::collections::HashMap;
use std::path::Path;
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn screen(core: &Core, id: &str) -> String {
    String::from_utf8_lossy(&core.term_snapshot(id).unwrap().data).into_owned()
}

/// O resultado do lote da sessão, se já publicado, e se o orquestrador já o recebeu.
fn resultado(session: &Path) -> Option<(String, bool)> {
    let id = delegate::requests(session).into_iter().next()?;
    let text = std::fs::read_to_string(delegate::result_file(session, &id)).ok()?;
    Some((text, delegate::marker(session, &id).exists()))
}

#[test]
#[ignore]
fn lote_real() {
    let repo = std::env::var("ORQ_REAL_REPO").expect("defina ORQ_REAL_REPO");
    let pair = std::env::var("ORQ_REAL").unwrap_or("codex,claude".into());
    let (orchestrator, executor) = pair.split_once(',').unwrap();
    let cheap = |tool: &str| if tool == "claude" { Choice::new("claude", "haiku", "") } else { Choice::new("codex", "", "low") };
    let real = Exes::real();
    let exes = Exes::new(real.claude(), real.codex(), env!("CARGO_BIN_EXE_orquestrador"));
    let (tx, events) = channel();
    let emit: Emit = Arc::new(move |event, payload| drop(tx.send((event.to_string(), payload))));
    // O slot do executor sai quando ele termina, então o log dele é montado dos pedaços que a saída entrega.
    let logs: Arc<Mutex<HashMap<String, Vec<u8>>>> = Arc::default();
    let sink = logs.clone();
    // As cópias dos lotes ficam fora das do app instalado.
    let places = Places { copias: std::env::temp_dir().join("orq-real-copias"), ..Places::real() };
    let core = Core::new(exes, places, std::env::temp_dir().join("orq-real-config.json"), emit)
        .with_term_out(Arc::new(move |id, _, bytes| sink.lock().unwrap().entry(id.to_string()).or_default().extend_from_slice(bytes)));
    core.set_project(Path::new(&repo)).unwrap();
    core.start_orchestrator(cheap(orchestrator), 120, 40).unwrap();
    core.apply_executor_choice(cheap(executor)).unwrap();
    let session = core.session_dir().unwrap();
    println!("sessão: {}", session.display());

    // O orquestrador é o único terminal em que alguém digita; o app já o abre sem o diálogo de confiança na pasta.
    std::thread::sleep(Duration::from_secs(8));
    core.term_write(ORCHESTRATOR, "Sem perguntas e sem skills: use a ferramenta delegar agora, numa única chamada, com um lote de duas tarefas: (1) Crie o arquivo e2e-a.txt contendo a palavra maçã. (2) Conte os arquivos versionados do repositório com git ls-files e responda só o número, sem tentar alternativas. Quando o resultado do lote chegar, responda so RECEBIDO e o executor_exit de cada uma.").unwrap();
    std::thread::sleep(Duration::from_millis(800));
    core.term_write(ORCHESTRATOR, "\r").unwrap();

    // O resultado só é publicado depois das tarefas e da revisão (com comandos de validação, também dela e das correções).
    let deadline = Instant::now() + Duration::from_secs(900);
    let (mut lote, mut ids) = (None, Vec::new());
    while Instant::now() < deadline && !lote.as_ref().is_some_and(|(_, entregue)| *entregue) {
        std::thread::sleep(Duration::from_millis(500));
        lote = resultado(&session);
        for (event, payload) in events.try_iter() {
            match event.as_str() {
                "node-added" => ids.push(payload["id"].as_str().unwrap().to_string()),
                "orchestrator-exit" => panic!("o orquestrador saiu: {payload}"),
                _ => {}
            }
            println!("{event}: {payload}");
        }
    }
    // Um instante para o orquestrador responder, para a resposta entrar no log dele.
    std::thread::sleep(Duration::from_secs(25));
    std::fs::write(std::env::temp_dir().join("orq-real-orchestrator.log"), screen(&core, ORCHESTRATOR)).unwrap();
    for id in &ids {
        let log = logs.lock().unwrap().remove(id).unwrap_or_default();
        std::fs::write(std::env::temp_dir().join(format!("orq-real-{id}.log")), log).unwrap();
    }
    core.shutdown();
    assert!(!session.exists());

    let (text, entregue) = lote.expect("o resultado do lote não foi publicado");
    println!("{text}");
    assert!(entregue, "o resultado não chegou ao orquestrador");
    assert!(text.ends_with("--- FIM ---\n"), "resultado incompleto");
    let (tarefas, resto) = text.split_once("--- GIT ---\n").expect("sem a seção GIT");
    assert!(tarefas.contains("--- EXECUTOR 1/2 ---\n") && tarefas.contains("--- EXECUTOR 2/2 ---\n"), "o lote não tem as duas tarefas");
    assert_eq!(tarefas.matches("\nexecutor_exit: 0\n").count(), 2, "um executor não concluiu");
    assert!(text.contains("--- ENTREGA ---\nLote L1 entregue") && Path::new(&repo).join("e2e-a.txt").is_file(), "o lote não entrou na pasta do projeto");
    let (git, revisao) = resto.split_once("--- REVISÃO ---\n").expect("sem a seção REVISÃO");
    assert!(git.contains("e2e-a.txt"), "a seção GIT não mostra o arquivo criado");
    assert!(!revisao.starts_with("(sem revisão") && !revisao.starts_with("(o revisor não concluiu"), "o lote não foi revisado");
}
