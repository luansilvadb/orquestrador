//! Medição com os CLIs reais (chama modelo, por isso `#[ignore]`): o Coordenador delega dois lotes que mexem na mesma linha, o
//! que acaba por último resolve o conflito no próprio terminal, e o commit tem um erro plantado que o revisor precisa achar e um agente
//! consertar. Uso, num repositório Git descartável, com o `cor.txt` e sem o `media.py`:
//!   $env:ORQ_REAL_REPO = 'C:\caminho\repo'; $env:ORQ_REAL = 'codex,claude'   # coordenador,agente
//!   cargo test -p orquestrador-app --test real -- --ignored --nocapture
use orquestrador_core::agents::cli::Exes;
use orquestrador_core::agents::delegate;
use orquestrador_core::agents::session::Places;
use orquestrador_core::config::Choice;
use orquestrador_core::core::{Core, Emit, COORDENADOR};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct Real {
    core: Core,
    session: PathBuf,
    eventos: Receiver<(String, Value)>,
    /// O título de cada agente que abriu.
    abertos: Vec<String>,
}

impl Real {
    fn digitar(&self, texto: &str) {
        self.core.term_write(COORDENADOR, texto).unwrap();
        std::thread::sleep(Duration::from_millis(800));
        self.core.term_write(COORDENADOR, "\r").unwrap();
    }

    /// Anota o que o app avisou desde a última vez.
    fn ler_eventos(&mut self) {
        for (evento, dados) in self.eventos.try_iter() {
            assert_ne!(evento, "coordenador-exit", "o Coordenador saiu: {dados}");
            if evento == "node-added" {
                self.abertos.push(dados["title"].as_str().unwrap().to_string());
            }
            println!("{evento}: {dados}");
        }
    }

    /// Espera o primeiro agente abrir.
    fn primeiro_agente(&mut self) {
        let limite = Instant::now() + Duration::from_secs(180);
        while self.abertos.is_empty() {
            assert!(Instant::now() < limite, "nenhum agente abriu\n{}", String::from_utf8_lossy(&self.core.term_snapshot(COORDENADOR).unwrap().data));
            std::thread::sleep(Duration::from_millis(500));
            self.ler_eventos();
        }
    }

    /// Espera o Coordenador receber `n` resultados ao todo e devolve todos.
    fn resultados(&mut self, n: usize) -> Vec<String> {
        let limite = Instant::now() + Duration::from_secs(900);
        loop {
            self.ler_eventos();
            let ids: Vec<String> = delegate::requests(&self.session).into_iter().filter(|id| delegate::marker(&self.session, id).exists()).collect();
            if ids.len() >= n {
                return ids.iter().map(|id| std::fs::read_to_string(delegate::result_file(&self.session, id)).unwrap()).collect();
            }
            std::fs::write(std::env::temp_dir().join("orq-real-coordenador.log"), self.core.term_snapshot(COORDENADOR).unwrap().data).unwrap();
            assert!(Instant::now() < limite, "faltam resultados: {ids:?}\n{}", String::from_utf8_lossy(&self.core.term_snapshot(COORDENADOR).unwrap().data));
            std::thread::sleep(Duration::from_millis(500));
        }
    }
}

#[test]
#[ignore]
fn conflito_e_commit_reais() {
    let repo = PathBuf::from(std::env::var("ORQ_REAL_REPO").expect("defina ORQ_REAL_REPO"));
    let par = std::env::var("ORQ_REAL").unwrap_or("codex,claude".into());
    let (coordenador, agente) = par.split_once(',').unwrap();
    let barato = |tool: &str| if tool == "claude" { Choice::new("claude", "haiku", "") } else { Choice::new("codex", "", "low") };
    let real = Exes::real();
    let exes = Exes::new(real.claude(), real.codex(), env!("CARGO_BIN_EXE_orquestrador"));
    let (tx, eventos) = channel();
    let emit: Emit = Arc::new(move |evento, dados| drop(tx.send((evento.to_string(), dados))));
    // A aba do agente fecha quando ele termina, então o log dele é montado dos pedaços que a saída entrega.
    let logs: Arc<Mutex<HashMap<String, Vec<u8>>>> = Arc::default();
    let sink = logs.clone();
    // As cópias dos lotes ficam fora das do app instalado.
    let places = Places { copias: std::env::temp_dir().join("orq-real-copias"), ..Places::real() };
    let core = Core::new(exes, places, std::env::temp_dir().join("orq-real-config.json"), emit)
        .with_term_out(Arc::new(move |id, _, bytes| sink.lock().unwrap().entry(id.to_string()).or_default().extend_from_slice(bytes)));
    core.set_project(&repo).unwrap();
    core.abrir_coordenador(barato(coordenador), 120, 40).unwrap();
    core.escolher_agentes(barato(agente)).unwrap();
    let mut r = Real { session: core.session_dir().unwrap(), core, eventos, abertos: Vec::new() };
    println!("sessão: {}", r.session.display());
    // Com a máquina ocupada o CLI demora a abrir, e o que se digita antes se perde.
    std::thread::sleep(Duration::from_secs(30));

    // A segunda ideia vem com a primeira já rodando: juntas, o Coordenador põe as duas no mesmo agente, e não há conflito.
    r.digitar("É um teste do app, sem perguntas e sem ler o projeto. Delegue agora uma tarefa só, copiada daqui: rode `sleep 90` e só depois, no cor.txt, troque a linha `cor: branca` por `cor: azul`.");
    r.primeiro_agente();
    std::thread::sleep(Duration::from_secs(10));
    r.digitar("Outra ideia, para outro lote, sem esperar nem mexer no que está rodando. Delegue agora, copiada daqui: no cor.txt, troque a linha `cor: branca` por `cor: branca, tamanho: grande`. Quando os dois resultados chegarem, responda só RECEBIDO.");
    let lotes = r.resultados(2);
    println!("{}", lotes.join("\n"));
    let cor = std::fs::read_to_string(repo.join("cor.txt")).unwrap();
    assert!(lotes.iter().all(|l| l.contains(" entregue: o trabalho")), "um lote não entrou");
    assert!(lotes.iter().any(|l| l.contains("o próprio agente resolveu")), "não houve conflito: repita");
    assert!(cor.contains("azul") && cor.contains("grande") && !cor.contains("<<<<"), "{cor}");
    assert_eq!(r.abertos.len(), 2, "o conflito não abre agente: {:?}", r.abertos);

    std::fs::write(repo.join("media.py"), "def media(valores):\n    \"\"\"A média aritmética dos valores.\"\"\"\n    return sum(valores) / (len(valores) - 1)\n").unwrap();
    r.digitar("Faça o commit agora com a mensagem `Cor, tamanho e média`, com a ferramenta commitar. Quando o resultado chegar, responda só RECEBIDO.");
    let commit = r.resultados(3).pop().unwrap();
    println!("{commit}");
    for (id, log) in logs.lock().unwrap().iter() {
        std::fs::write(std::env::temp_dir().join(format!("orq-real-{id}.log")), log).unwrap();
    }
    r.core.shutdown();
    assert!(!Path::new(&r.session).exists());
    assert!(commit.contains("--- CONSERTO ---"), "o revisor não achou o erro plantado");
    assert!(commit.starts_with("Commit "), "a revisão barrou o que estava certo");
    assert!(commit.contains(" com 2 arquivo(s):"), "entrou no commit algo que a revisão gerou");
    assert!(!std::fs::read_to_string(repo.join("media.py")).unwrap().contains("- 1"), "o erro entrou no commit");
}
