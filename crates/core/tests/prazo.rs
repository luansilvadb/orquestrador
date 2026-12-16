#![cfg(windows)]

use orquestrador_core::{platform, proc};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Barrier;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const MODE: &str = "ORQ_PRAZO_TEST_MODE";
const READY: &str = "ORQ_PRAZO_TEST_READY";
const PRAZO: Duration = Duration::from_secs(2);
const MARGEM: Duration = Duration::from_secs(4);

#[test]
fn cli_auxiliar() {
    let Ok(mode) = std::env::var(MODE) else {
        return;
    };
    match mode.as_str() {
        "descendente" => {
            println!("DESCENDENTE-OUT");
            eprintln!("DESCENDENTE-ERR");
            io::stdout().flush().unwrap();
            io::stderr().flush().unwrap();
            let pid = std::process::id();
            let started = platform::start_time(pid).expect("o descendente está vivo");
            let mut marker = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(std::env::var_os(READY).unwrap())
                .unwrap();
            writeln!(marker, "{pid} {started}").unwrap();
            thread::sleep(Duration::from_secs(20));
        }
        "pai-sai" | "pai-vivo" => {
            println!("PAI-OUT");
            eprintln!("PAI-ERR");
            io::stdout().flush().unwrap();
            io::stderr().flush().unwrap();
            let child = helper(
                "descendente",
                Some(Path::new(&std::env::var_os(READY).unwrap())),
            )
            .spawn()
            .unwrap();
            aguardar_pronto(Path::new(&std::env::var_os(READY).unwrap()));
            drop(child);
            if mode == "pai-vivo" {
                thread::sleep(Duration::from_secs(30));
            }
        }
        "sem-entrada" => thread::sleep(Duration::from_secs(30)),
        "saida-grande" => {
            io::stdout().write_all(&vec![b'O'; 1024 * 1024]).unwrap();
            io::stderr().write_all(&vec![b'E'; 1024 * 1024]).unwrap();
        }
        _ => panic!("modo auxiliar desconhecido: {mode}"),
    }
}

#[test]
fn pai_que_sai_e_descendente_que_segura_os_pipes_estouram_e_sao_encerrados() {
    let marker = marker();
    let started = Instant::now();
    let saida =
        proc::saida_com_prazo(helper("pai-sai", Some(&marker.arquivo)), b"", PRAZO).unwrap();
    assert!(
        started.elapsed() < PRAZO + MARGEM,
        "retorno demorou {:?}",
        started.elapsed()
    );
    assert!(saida.estourou);
    assert!(
        saida.status.success(),
        "o status de saída do pai deve ser preservado"
    );
    assert!(contem(&saida.out, b"PAI-OUT"));
    assert!(contem(&saida.err, b"PAI-ERR"));
    assert!(contem(&saida.out, b"DESCENDENTE-OUT"));
    assert!(contem(&saida.err, b"DESCENDENTE-ERR"));
    let (pid, created) = dono(&marker.arquivo);
    aguardar_morto(pid, created);
}

#[test]
fn pai_vivo_e_descendente_sao_encerrados_no_prazo() {
    let marker = marker();
    let started = Instant::now();
    let saida =
        proc::saida_com_prazo(helper("pai-vivo", Some(&marker.arquivo)), b"", PRAZO).unwrap();
    assert!(
        started.elapsed() < PRAZO + MARGEM,
        "retorno demorou {:?}",
        started.elapsed()
    );
    assert!(saida.estourou);
    assert!(!saida.status.success());
    assert!(contem(&saida.out, b"DESCENDENTE-OUT"));
    assert!(contem(&saida.err, b"DESCENDENTE-ERR"));
    let (pid, created) = dono(&marker.arquivo);
    aguardar_morto(pid, created);
}

#[test]
fn escrita_de_entrada_grande_nao_prende_o_retorno() {
    let input = vec![b'I'; 16 * 1024 * 1024];
    let started = Instant::now();
    let saida = proc::saida_com_prazo(helper("sem-entrada", None), &input, PRAZO).unwrap();
    assert!(
        started.elapsed() < PRAZO + MARGEM,
        "retorno demorou {:?}",
        started.elapsed()
    );
    assert!(saida.estourou);
    assert!(!saida.status.success());
}

#[test]
fn leitura_de_stdout_e_stderr_grandes_acontece_em_paralelo() {
    let saida =
        proc::saida_com_prazo(helper("saida-grande", None), b"", Duration::from_secs(10)).unwrap();
    assert!(saida.status.success() && !saida.estourou);
    assert_eq!(
        saida.out.iter().filter(|&&byte| byte == b'O').count(),
        1024 * 1024
    );
    assert_eq!(
        saida.err.iter().filter(|&&byte| byte == b'E').count(),
        1024 * 1024
    );
}

/// O `spawn_com_prazo` cria o processo suspenso: o filho só chega a criar o neto se foi retomado, e o neto nasce
/// dentro do Job, então morre quando o Job é encerrado.
#[test]
fn filho_retomado_roda_e_o_neto_morre_com_o_job() {
    let marker = marker();
    let mut cmd = helper("pai-vivo", Some(&marker.arquivo));
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    let (mut child, job) = platform::spawn_com_prazo(&mut cmd).unwrap();
    // A linha inteira do marcador, e não só o arquivo: o neto o cria antes de escrever nele.
    let deadline = Instant::now() + Duration::from_secs(20);
    while !std::fs::read_to_string(&marker.arquivo).is_ok_and(|linha| linha.ends_with('\n')) {
        assert!(Instant::now() < deadline, "o filho ficou suspenso ou não criou o neto");
        thread::sleep(Duration::from_millis(10));
    }
    let (pid, created) = dono(&marker.arquivo);
    assert_eq!(proc::owner_state(pid, created), proc::Owner::Alive);
    assert!(job.pids().unwrap().contains(&pid), "o neto ficou fora do Job");
    job.kill();
    assert!(!child.wait().unwrap().success());
    aguardar_morto(pid, created);
}

/// Medida, não verificação: quanto custa um `git --version` pelo `saida_com_prazo` com 1, 8 e 24 ao mesmo tempo.
#[test]
#[ignore = "medida de desempenho; rode à mão com --ignored --nocapture"]
fn medida_do_lancamento_com_prazo() {
    const RODADAS: usize = 20;
    for simultaneos in [1, 8, 24] {
        let mut tempos = Vec::new();
        for _ in 0..RODADAS {
            let largada = Barrier::new(simultaneos);
            thread::scope(|escopo| {
                let lancamentos: Vec<_> = (0..simultaneos)
                    .map(|_| {
                        escopo.spawn(|| {
                            let mut cmd = proc::quiet("git");
                            cmd.arg("--version");
                            largada.wait();
                            let inicio = Instant::now();
                            let saida = proc::saida_com_prazo(cmd, b"", Duration::from_secs(60)).unwrap();
                            let tempo = inicio.elapsed();
                            assert!(saida.status.success() && !saida.estourou);
                            tempo
                        })
                    })
                    .collect();
                tempos.extend(lancamentos.into_iter().map(|t| t.join().unwrap()));
            });
        }
        tempos.sort();
        let ms = |tempo: Duration| tempo.as_secs_f64() * 1000.0;
        let media = ms(tempos.iter().sum::<Duration>() / tempos.len() as u32);
        let p95 = ms(tempos[(tempos.len() * 95).div_ceil(100) - 1]);
        println!("{simultaneos:>2} simultâneos ({} amostras): média {media:.0} ms, p95 {p95:.0} ms", tempos.len());
    }
}

fn helper(mode: &str, marker: Option<&Path>) -> Command {
    let executable = std::env::current_exe().unwrap();
    let mut cmd = proc::quiet(executable.to_string_lossy().as_ref());
    cmd.args(["--exact", "cli_auxiliar", "--nocapture"])
        .env(MODE, mode);
    if let Some(marker) = marker {
        cmd.env(READY, marker);
    }
    cmd
}

struct Marcador {
    diretorio: PathBuf,
    arquivo: PathBuf,
}

impl Drop for Marcador {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.arquivo);
        let _ = std::fs::remove_dir(&self.diretorio);
    }
}

fn marker() -> Marcador {
    loop {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let diretorio =
            std::env::temp_dir().join(format!("orq-prazo-{}-{unique}", std::process::id()));
        match std::fs::create_dir(&diretorio) {
            Ok(()) => {
                return Marcador {
                    arquivo: diretorio.join("descendente.pid"),
                    diretorio,
                };
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => panic!("não foi possível criar diretório temporário: {error}"),
        }
    }
}

fn aguardar_pronto(marker: &Path) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !marker.exists() {
        assert!(
            Instant::now() < deadline,
            "descendente não criou o marcador"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

fn dono(marker: &Path) -> (u32, u64) {
    let contents = std::fs::read_to_string(marker).unwrap();
    let mut fields = contents.split_whitespace();
    let pid = fields.next().unwrap().parse().unwrap();
    let created = fields.next().unwrap().parse().unwrap();
    assert!(fields.next().is_none(), "marcador inválido: {contents:?}");
    (pid, created)
}

fn aguardar_morto(pid: u32, created: u64) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if proc::owner_state(pid, created) == proc::Owner::Dead {
            return;
        }
        thread::sleep(Duration::from_millis(20));
    }
    panic!("o descendente {pid} continuou vivo após o retorno");
}

fn contem(bytes: &[u8], needle: &[u8]) -> bool {
    bytes.windows(needle.len()).any(|window| window == needle)
}
