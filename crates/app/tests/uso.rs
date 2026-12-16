//! A leitura do uso do plano com processo de verdade, o `fake_cli` no lugar do claude e do codex. O teste `#[ignore]` usa
//! os CLIs reais (só leitura, sem gastar cota): `cargo test -p orquestrador-app --test uso -- --ignored --nocapture`.
use orquestrador_core::clis::{self, Cli};
use orquestrador_core::platform::{situacao_do_processo, Situacao};
use orquestrador_core::uso::{self, Resultado};
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// `ORQ_FAKE_USO` vale para o processo de teste inteiro: cada teste que abre o falso segura esta trava.
static AMBIENTE: Mutex<()> = Mutex::new(());

fn ambiente(mudo: Option<&PathBuf>) -> MutexGuard<'static, ()> {
    let trava = AMBIENTE.lock().unwrap_or_else(|e| e.into_inner());
    match mudo {
        Some(pids) => {
            std::env::set_var("ORQ_FAKE_USO", "mudo");
            std::env::set_var("ORQ_FAKE_USO_PIDS", pids);
        }
        None => std::env::remove_var("ORQ_FAKE_USO"),
    }
    trava
}

/// Primeiro ancestral com `examples\fake_cli.exe`, como em `tests/lote.rs`.
fn falso() -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    exe.ancestors().map(|d| d.join("examples").join("fake_cli.exe")).find(|p| p.is_file()).unwrap_or_else(|| {
        panic!("falta examples\\fake_cli.exe em algum ancestral de {} (rode `cargo test`, que compila os exemplos)", exe.display())
    })
}

#[test]
fn le_o_claude_e_o_codex() {
    let _trava = ambiente(None);
    for (cli, rotulos, semana) in [
        (Cli::Claude, &["Sessão", "Semana", "Semana · Fable"][..], 59.2),
        (Cli::Codex, &["Sessão", "Semana"][..], 25.0),
    ] {
        let antes = uso::agora();
        let resultado = uso::ler(cli, &falso(), uso::PRAZO);
        let Resultado::Plano(leitura) = resultado else { panic!("{cli:?}: {resultado:?}") };
        assert_eq!(leitura.conta.as_deref(), Some("pessoa@exemplo.com"), "{cli:?}");
        assert!(leitura.lida_em >= antes && leitura.lida_em <= uso::agora(), "{cli:?}");
        let vigente = leitura.vigente(uso::agora()).expect("o falso manda resets no futuro");
        assert_eq!(vigente.janelas.iter().map(|j| j.rotulo.as_str()).collect::<Vec<_>>(), rotulos, "{cli:?}");
        assert!((vigente.semana_do_anel().unwrap().usado - semana).abs() < 0.01, "{cli:?}");
        let falta = vigente.sessao().unwrap().reset.unwrap() - leitura.lida_em;
        assert!((7100..=7200).contains(&falta), "{cli:?}: a sessão volta em 2 h, não em {falta} s");
    }
}

/// O falso mudo não responde nem sai, e o filho dele segura a saída: a leitura volta no prazo com a árvore inteira morta.
#[test]
fn mudo_estoura_o_prazo_e_nao_sobra_processo() {
    let pids = std::env::temp_dir().join(format!("orq-uso-{}.pids", std::process::id()));
    let _trava = ambiente(Some(&pids));
    let prazo = Duration::from_secs(2);
    for cli in [Cli::Claude, Cli::Codex] {
        let _ = std::fs::remove_file(&pids);
        let inicio = Instant::now();
        let resultado = uso::ler(cli, &falso(), prazo);
        let durou = inicio.elapsed();
        assert!(matches!(&resultado, Resultado::Falha(motivo) if motivo.contains("não respondeu em 2 s")), "{cli:?}: {resultado:?}");
        assert!(durou >= prazo && durou < prazo + Duration::from_secs(5), "{cli:?}: {durou:?}");
        let lidos = std::fs::read_to_string(&pids).expect("o falso gravou os PIDs");
        let lidos: Vec<u32> = lidos.split_whitespace().map(|p| p.parse().unwrap()).collect();
        assert_eq!(lidos.len(), 2, "o falso e o filho dele");
        for pid in lidos {
            let limite = Instant::now() + Duration::from_secs(5);
            while matches!(situacao_do_processo(pid), Situacao::Lido { rodando: true, .. }) {
                assert!(Instant::now() < limite, "{cli:?}: o processo {pid} continua vivo");
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
    let _ = std::fs::remove_file(&pids);
    std::env::remove_var("ORQ_FAKE_USO");
    std::env::remove_var("ORQ_FAKE_USO_PIDS");
}

#[test]
fn exe_que_nao_existe_e_falha() {
    let resultado = uso::ler(Cli::Codex, &std::env::temp_dir().join("nao-existe").join("codex.exe"), uso::PRAZO);
    assert!(matches!(&resultado, Resultado::Falha(motivo) if motivo.starts_with("Codex: não iniciou")), "{resultado:?}");
}

/// Só imprime rótulos, percentuais e resets: nunca a conta.
#[test]
#[ignore]
fn uso_com_os_clis_reais() {
    for cli in [Cli::Claude, Cli::Codex] {
        let exe = clis::localizar(&clis::Real, cli).unwrap_or_else(|| panic!("{cli:?} não está instalado"));
        let inicio = Instant::now();
        let resultado = uso::ler(cli, &exe, uso::PRAZO);
        println!("{cli:?} ({:.1} s)", inicio.elapsed().as_secs_f32());
        match resultado {
            Resultado::Plano(leitura) => {
                for j in &leitura.janelas {
                    let reset = j.reset.map_or_else(|| "sem reset".into(), |r| {
                        format!("volta em {} (unix {r})", uso::formatar_reset(r - leitura.lida_em))
                    });
                    println!("  {:<16} {:>5.1}% usado · {reset}", j.rotulo, j.usado);
                }
                println!("  conta informada: {}", leitura.conta.is_some());
            }
            Resultado::SemLogin => println!("  sem login"),
            Resultado::SemPlano => println!("  sem plano"),
            Resultado::Falha(motivo) => {
                let sem_email: Vec<&str> = motivo.split_whitespace().filter(|p| !p.contains('@')).collect();
                panic!("{cli:?}: {}", sem_email.join(" "));
            }
        }
    }
}
