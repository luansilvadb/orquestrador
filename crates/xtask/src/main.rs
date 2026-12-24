//! Tarefas do projeto em Rust: `cargo xtask <comando>`.
mod despejar;
mod limpar;
mod medir;
mod saude;

use std::path::{Path, PathBuf};

const AJUDA: &str = "uso: cargo xtask <comando>
  limpar-target             cargo clean se target passar do teto (ORQUESTRADOR_TARGET_MAX_GB, padrão 30)
  medir [opções]            medição de desempenho do orquestrador
  medir saude <pasta> ...   tempo e memória do motor da rota Saúde numa pasta
  saude <pasta> [--sem-ferramentas]   a lista da Saúde de uma pasta; sem as ferramentas, só o que o próprio motor acha
  despejar <linhas> <tag> [linhas/s] [--esperar <arquivo>]   gerador de saída para as medições";

fn raiz() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().and_then(Path::parent).map(Path::to_path_buf).unwrap_or_default()
}

fn main() {
    // Chamado pelo Cargo no lugar do compilador, a pedido do motor da Saúde.
    if let Some(codigo) = orquestrador_core::ide::saude::compilar() {
        std::process::exit(codigo);
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let resto = args.get(1..).unwrap_or(&[]);
    let r: Result<(), String> = match args.first().map(String::as_str) {
        Some("limpar-target") => {
            limpar::run(&raiz());
            Ok(())
        }
        Some("medir") => medir::run(&raiz(), resto),
        Some("despejar") => despejar::run(resto),
        Some("saude") => saude::run(resto),
        _ => {
            println!("{AJUDA}");
            Ok(())
        }
    };
    if let Err(e) = r {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
