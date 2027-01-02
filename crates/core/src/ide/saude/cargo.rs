//! O Cargo como as ferramentas de Rust o rodam: numa pasta de build só da Saúde, para ler o que o compilador avisa.
use super::ferramenta::executar;
use super::funcoes::marca;
use crate::proc;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// A primeira vez compila as dependências do projeto, e uma ferramenta espera a outra largar a pasta de build.
const PRAZO: Duration = Duration::from_secs(20 * 60);

pub(super) const NAO_COMPILA: &str = "o projeto não compila";

#[derive(Deserialize)]
pub(super) struct Projeto {
    pub workspace_root: PathBuf,
    target_directory: PathBuf,
}

/// Uma linha da saída do Cargo; só as do compilador têm `message`.
#[derive(Deserialize)]
struct Linha {
    message: Option<Aviso>,
}

#[derive(Deserialize)]
pub(super) struct Aviso {
    message: Option<String>,
    code: Option<Codigo>,
    spans: Vec<Trecho>,
}

#[derive(Deserialize)]
struct Codigo {
    code: String,
}

#[derive(Deserialize)]
pub(super) struct Trecho {
    /// Relativo à raiz do workspace.
    pub file_name: String,
    #[serde(default)]
    pub byte_start: usize,
    #[serde(default)]
    pub byte_end: usize,
    pub line_start: u32,
    is_primary: bool,
    expansion: Option<Box<Expansao>>,
}

#[derive(Deserialize)]
struct Expansao {
    span: Trecho,
}

impl Aviso {
    pub(super) fn codigo(&self) -> &str {
        self.code.as_ref().map_or("", |c| &c.code)
    }

    pub(super) fn texto(&self) -> &str {
        self.message.as_deref().unwrap_or_default()
    }

    /// De que trecho ele fala.
    pub(super) fn trecho(&self) -> Option<&Trecho> {
        self.spans.iter().find(|t| t.is_primary)
    }
}

impl Trecho {
    /// O próprio trecho e, quando ele vem de uma macro, o de quem a chamou, até o que está escrito fora de todas.
    pub(super) fn de_dentro_para_fora(&self) -> impl Iterator<Item = &Trecho> {
        std::iter::successors(Some(self), |t| t.expansion.as_ref().map(|e| &e.span))
    }
}

impl Projeto {
    /// O do `Cargo.toml` de `pasta`.
    pub(super) fn de(pasta: &Path) -> Result<Projeto, String> {
        let saida = executar(comando(pasta, &["metadata", "--no-deps", "--offline", "--format-version", "1"]), "Cargo", PRAZO)?;
        serde_json::from_slice(&saida.out).map_err(|_| motivo(&saida.err))
    }

    /// A pasta em que se compila, dentro da `target` do projeto: na do usuário, um esperaria o outro, e os dois recompilariam o
    /// que o outro fez.
    pub(super) fn destino(&self) -> Result<PathBuf, String> {
        // Numa `target` de fora, que pode ser de vários projetos, o Cargo toma um pacote pelo de mesmo nome do outro.
        let so_deste = self.target_directory.starts_with(&self.workspace_root);
        let nome = if so_deste { "saude".into() } else { format!("saude-{:08x}", marca(&self.workspace_root.to_string_lossy())) };
        let destino = self.target_directory.join(nome);
        // O projeto pode não ignorar a `target` dele: esta parte se ignora sozinha, e não aparece no Git.
        std::fs::create_dir_all(&destino).and_then(|()| std::fs::write(destino.join(".gitignore"), "*\n")).map_err(|e| sem_gravar(&destino, &e))?;
        Ok(destino)
    }
}

/// Depois de quanto tempo sem uso a compilação da Saúde sai: são gigabytes em cada projeto, e ela se refaz.
const SEM_USO: Duration = Duration::from_secs(3 * 24 * 60 * 60);

/// Apaga a compilação da Saúde parada há mais de `SEM_USO` em `projeto` e nas pastas logo dentro dele (a `src-tauri` de um app
/// Tauri). O `.gitignore` dela, que `destino` regrava a cada uso, diz que a pasta é da Saúde e quando foi usada.
pub fn largar_compilacao_parada(projeto: &Path) {
    let dentro = std::fs::read_dir(projeto).into_iter().flatten().flatten().map(|e| e.path());
    for alvo in std::iter::once(projeto.to_path_buf()).chain(dentro).map(|p| p.join("target")) {
        for pasta in std::fs::read_dir(alvo).into_iter().flatten().flatten().filter(|e| e.file_name().to_string_lossy().starts_with("saude")) {
            let marca = pasta.path().join(".gitignore");
            let parada = std::fs::metadata(&marca).and_then(|m| m.modified()).is_ok_and(|em| em.elapsed().is_ok_and(|ha| ha >= SEM_USO));
            if parada && std::fs::read_to_string(&marca).is_ok_and(|t| t == "*\n") {
                crate::agents::session::remove_dir(&pasta.path());
            }
        }
    }
}

pub(super) fn sem_gravar(onde: &Path, erro: &std::io::Error) -> String {
    format!("não deu para gravar em {} ({erro})", onde.display())
}

fn comando(pasta: &Path, args: &[&str]) -> Command {
    let mut cmd = proc::quiet("cargo");
    // Sem isto, o rustup baixaria sozinho a versão de Rust que o projeto pede.
    cmd.env("RUSTUP_AUTO_INSTALL", "0").current_dir(pasta).args(args).arg("--manifest-path").arg(pasta.join("Cargo.toml"));
    cmd
}

/// A saída do comando `sub` do Cargo no projeto de `pasta`, compilado em `destino`. `completar` põe o que é de cada ferramenta.
pub(super) fn compilar(pasta: &Path, destino: &Path, sub: &str, completar: impl FnOnce(&mut Command)) -> Result<Vec<u8>, String> {
    let mut cmd = comando(pasta, &[sub, "--workspace", "--locked", "--message-format=json"]);
    // Metade dos núcleos: o usuário segue trabalhando.
    let nucleos = std::thread::available_parallelism().map_or(1, |n| n.get().div_ceil(2));
    cmd.arg("--target-dir").arg(destino).arg(format!("-j{nucleos}"));
    completar(&mut cmd);
    let saida = executar(cmd, "Cargo", PRAZO)?;
    if saida.status.success() { Ok(saida.out) } else { Err(motivo(&saida.err)) }
}

/// O que o compilador avisou, na saída do Cargo.
pub(super) fn avisos(saida: &[u8]) -> impl Iterator<Item = Aviso> + '_ {
    saida.split(|&b| b == b'\n').filter_map(|linha| serde_json::from_slice::<Linha>(linha).ok()?.message)
}

/// Por que o Cargo falhou, em poucas palavras.
fn motivo(erro: &[u8]) -> String {
    let erro = String::from_utf8_lossy(erro);
    let tem = |trecho: &str| erro.contains(trecho);
    if tem("no such command: `clippy`") || tem("cargo-clippy") {
        "o Clippy não está instalado".into()
    } else if tem("--locked") {
        "o Cargo.lock está desatualizado".into()
    } else if tem("could not compile") {
        NAO_COMPILA.into()
    } else {
        let linha = erro.lines().find_map(|l| l.strip_prefix("error: ")).unwrap_or("sem explicação");
        format!("o Cargo falhou ({})", linha.trim_end_matches('.'))
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn o_motivo_da_falha_cabe_numa_linha() {
        assert_eq!(motivo(b"error: no such command: `clippy`\n"), "o Clippy n\u{e3}o est\u{e1} instalado");
        assert_eq!(motivo(b"error[E0425]: x\nerror: could not compile `a` (lib) due to 1 previous error\n"), NAO_COMPILA);
        let trava = b"error: cannot update the lock file D:\\a\\Cargo.lock because --locked was passed to prevent this\n";
        assert_eq!(motivo(trava), "o Cargo.lock est\u{e1} desatualizado");
        assert_eq!(motivo(b"error: failed to parse manifest.\n"), "o Cargo falhou (failed to parse manifest)");
    }

    /// Só a pasta da Saúde parada há dias sai; a usada há pouco, a compilação do projeto e a de outro dono ficam.
    #[test]
    fn a_compilacao_parada_ha_dias_sai() {
        let tmp = crate::testutil::Tmp::new("orq-saude", "parada");
        let velha = std::time::SystemTime::now() - SEM_USO;
        for (pasta, marca, quando) in [("target/saude", "*\n", velha), ("app/target/saude-0a", "*\n", velha), ("nova/target/saude", "*\n", std::time::SystemTime::now()), ("outra/target/saude", "", velha)] {
            let marca_dela = tmp.0.join(pasta).join(".gitignore");
            crate::testutil::write(&tmp.0, &format!("{pasta}/.gitignore"), marca);
            std::fs::File::options().write(true).open(marca_dela).unwrap().set_modified(quando).unwrap();
        }
        crate::testutil::write(&tmp.0, "target/debug/x", "");
        largar_compilacao_parada(&tmp.0);
        let ha = |p: &str| tmp.0.join(p).exists();
        assert!(!ha("target/saude") && !ha("app/target/saude-0a"));
        assert!(ha("target/debug/x") && ha("nova/target/saude") && ha("outra/target/saude"));
    }
}
