//! O app no lugar do compilador. O Cargo compila o projeto onde ele está, e chama este executável para cada pacote dele: daqui o
//! compilador de verdade recebe o mesmo pedido, só que com o código da cópia. O que se compila roda onde sempre rodou: o
//! `build.rs` acha o que precisa e o Git ignora.
use crate::proc;
use std::ffi::{OsStr, OsString};
use std::io;
use std::path::Path;
use std::process::Command;

const PROJETO: &str = "ORQUESTRADOR_SAUDE_PROJETO";
const COPIA: &str = "ORQUESTRADOR_SAUDE_COPIA";

/// Faz o Cargo de `cmd` chamar este executável, que tem de começar por `compilar`.
pub(super) fn usar_a_copia(cmd: &mut Command, projeto: &Path, copia: &Path) -> Result<(), String> {
    let eu = std::env::current_exe().map_err(|e| format!("não se sabe onde está o app ({e})"))?;
    // Um cache de compilação no caminho não saberia o que é este compilador.
    cmd.env("RUSTC_WRAPPER", "").env("RUSTC_WORKSPACE_WRAPPER", eu).env(PROJETO, projeto).env(COPIA, copia);
    Ok(())
}

/// Se foi o Cargo que chamou este executável no lugar do compilador, compila e devolve o código com que sair.
pub fn compilar() -> Option<i32> {
    let (projeto, copia) = (std::env::var_os(PROJETO)?, std::env::var_os(COPIA)?);
    let mut args = std::env::args_os().skip(1);
    let rustc = args.next()?;
    let codigo = chamar(&rustc, args.collect(), Path::new(&projeto), Path::new(&copia)).unwrap_or_else(|e| {
        eprintln!("error: {}: {e}", rustc.to_string_lossy());
        1
    });
    Some(codigo)
}

fn chamar(rustc: &OsStr, args: Vec<OsString>, projeto: &Path, copia: &Path) -> io::Result<i32> {
    let aqui = std::env::current_dir()?;
    let mut cmd = proc::quiet(&rustc.to_string_lossy());
    // Quando eles passam do que cabe num comando, o Cargo os manda num arquivo, um por linha.
    let num_arquivo = match &args[..] {
        [um] => um.to_str().and_then(|um| um.strip_prefix('@')).map(String::from),
        _ => None,
    };
    let Some(arquivo) = num_arquivo else {
        return Ok(cmd.args(com_a_copia(args, &aqui, projeto, copia)).status()?.code().unwrap_or(1));
    };
    let args = com_a_copia(std::fs::read_to_string(&arquivo)?.lines().map(OsString::from).collect(), &aqui, projeto, copia);
    let linhas: Vec<_> = args.iter().map(|arg| arg.to_string_lossy()).collect();
    // Ao lado do dele, com o nome inteiro, que é o que muda de uma compilação para outra ao mesmo tempo.
    let trocados = format!("{arquivo}.saude");
    std::fs::write(&trocados, linhas.join("\n"))?;
    let saida = cmd.arg(format!("@{trocados}")).status();
    let _ = std::fs::remove_file(&trocados);
    Ok(saida?.code().unwrap_or(1))
}

/// Os argumentos do compilador com o arquivo da cópia no lugar do que é do projeto, e com os avisos que o grafo lê, que nem o
/// projeto que os cala desliga. O que não compila código do projeto fica como veio.
/// O Cargo não sabe do que se faz aqui: quem mudar isto muda também `pontos::COMPILADO`, para a cópia mudar e ele recompilar.
fn com_a_copia(mut args: Vec<OsString>, aqui: &Path, projeto: &Path, copia: &Path) -> Vec<OsString> {
    let na_copia = |arg: &OsString| {
        let arquivo = Path::new(arg);
        let rel = (arquivo.extension() == Some(OsStr::new("rs"))).then(|| aqui.join(arquivo))?;
        Some(copia.join(rel.strip_prefix(projeto).ok()?)).filter(|novo| novo.is_file())
    };
    let Some((i, novo)) = args.iter().enumerate().find_map(|(i, arg)| Some((i, na_copia(arg)?))) else { return args };
    args[i] = novo.into();
    if !args.iter().any(|arg| arg.to_string_lossy().starts_with("--cap-lints")) {
        args.push("--cap-lints=warn".into());
    }
    args.extend(["--force-warn=deprecated", "--force-warn=unknown_lints"].map(OsString::from));
    args
}

#[cfg(test)]
mod testes {
    use super::*;
    use crate::testutil::{write, Tmp};

    #[test]
    fn so_o_codigo_do_projeto_vira_o_da_copia() {
        let t = Tmp::new("orq-grafo", "compilador");
        write(&t.0, "copia/a/src/lib.rs", "");
        let (projeto, copia) = (t.0.join("projeto"), t.0.join("copia"));
        let trocar = |args: &[&str]| {
            let args = com_a_copia(args.iter().map(OsString::from).collect(), &projeto, &projeto, &copia);
            args.into_iter().map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>()
        };
        let novo = copia.join("a/src/lib.rs").to_string_lossy().into_owned();
        let avisos = ["--cap-lints=warn", "--force-warn=deprecated", "--force-warn=unknown_lints"];
        assert_eq!(trocar(&["--crate-name", "a", "a/src/lib.rs"]), [&["--crate-name", "a", &novo][..], &avisos].concat());
        for igual in [&["-vV"][..], &["--crate-name", "b", "b/src/lib.rs"]] {
            assert_eq!(trocar(igual), igual);
        }
    }
}
